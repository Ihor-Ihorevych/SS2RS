//! The original's look for the menus (T10-047), drawn from the player's own game data.
//!
//! The screens of `Menus/*.rsc` are 640 by 480; positions here are those of their gadgets, stretched to the
//! 16:9 canvas (pictures and text keep their shapes). Text is the game's own bitmap fonts at the scales of
//! `Databases/MenuLayout.rsc`. Pictures are named by [`MenuImage`]; the app loads them.
//!
//! [`MenuSkin::draw`] draws the screens that have the original's layout (main, single player, difficulty,
//! pause). [`MenuSkin::draw_list`] puts the same background, fonts and highlight on any other screen's
//! [`DrawList`] (options, level list, statistics, ...), keeping its positions.

use std::borrow::Cow;

use crate::draw::{Color, DrawList, TextAlign, TextRun};
use crate::finger::{self, Stack};
use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};
use crate::hud::{BitmapFont, HAlign, HudFrame, HudImage, PadPicture};
use crate::l10n::StringTable;
use crate::menu::{Item, Menu, ScreenId, items};
use crate::menu_strings::menu_text;
use crate::options_panel::OptionsView;
use crate::side_actions::Side;
use crate::statistics_screen::Medal;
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
    /// The rounded end of an option's box, a slider's and a key's (`Menu/textbox_corner`).
    TextBoxCorner,
    /// The middle of that box (`Menu/textbox_tile`).
    TextBoxTile,
    /// The rounded end of the part of a slider's box up to its value (`Menu/textbox_corner_fill`).
    TextBoxCornerFill,
    /// The middle of that part (`Menu/textbox_tile_fill`).
    TextBoxTileFill,
    /// The mark at a slider's value (`Menu/bar_marker`).
    BarMarker,
    /// The head of difficulty 0 (Tourist) to 4 (Serious) (`Menu/Difficulty*`).
    Difficulty(u8),
    /// The Enter key of the button bar (`Menu/PC_Enter`).
    Enter,
    /// The Escape key of the button bar (`Menu/PC_Esc`).
    Esc,
    /// A button of the pad, in the button bar while a pad is in use (`Menu/A_button` and the others).
    Pad(PadPicture),
    /// A medal of the statistics screen (`Menu/serious_medal`, `gold_medal`, `silver_medal`, `bronze_medal`).
    Medal(Medal),
    /// The picture of the level of the save under the focus, set by the host (T10-033).
    Level,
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
const VERDANA_SCALE: f32 = 0.25;

/// A font of the menus' layouts by the size the layout asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutFont {
    /// `SeriousZurich`.
    Zurich,
    /// `SeriousVerdana`.
    Verdana,
    /// `SeriousVerdanaLarge`.
    VerdanaLarge,
}

/// The tints of the three background layouts (`CMSMainMenuUnderlay`, `CMSUnderlay`, the in-game box).
const MAIN_TINT: Color = rgb(0x6D, 0x6D, 0x6D);
const UNDERLAY_TINT: Color = rgb(0xBE, 0xBE, 0xBE);
const BOX_TINT: Color = rgb(0x71, 0xA3, 0xF1);
/// The button bar's and the difficulty text's colour.
const PALE_BLUE: Color = rgb(0xCA, 0xCD, 0xFF);
/// A menu item without the focus.
const IDLE_TEXT: Color = rgb(0x7F, 0x7F, 0x7F);
const WHITE: Color = rgb(0xFF, 0xFF, 0xFF);
/// The value of an options row that waits for Apply.
const PENDING_TEXT: Color = rgb(0xFF, 0xD0, 0x60);

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0])
}

/// The focused item's brightness at `time` seconds: a sine between grey 0x90 and white, as the original pulses it.
/// The period of one second is a stand-in: the original's was not read (`docs/re/gui.md`).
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

/// The original's screen whose keys the texts of `screen` are looked up by.
fn page_of(screen: ScreenId) -> &'static str {
    match screen {
        ScreenId::Title | ScreenId::Main | ScreenId::MainContinue => "MainMenu",
        ScreenId::SingleNew | ScreenId::SingleContinue => "Singleplayer",
        ScreenId::Difficulty => "SelectDifficulty",
        ScreenId::PauseOriginal
        | ScreenId::PauseHost
        | ScreenId::PauseServer
        | ScreenId::PauseServerLevels
        | ScreenId::Pause => "InGameMenu",
        ScreenId::GameOver => "GameOver",
        ScreenId::Cheats => "Cheats",
        _ => "Options",
    }
}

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
        // The original's rows begin at 170. Ours are more than its own, so they begin two rows higher (T10-171, T10-229): the last one
        // stands over the button bar and not on it.
        ScreenId::Title => (425.0, 120.0 + 25.0 * i, 320.0, HAlign::Right),
        // The first row, "Continue Playing", is there only with a saved game.
        ScreenId::SingleContinue => (320.0, 210.0 + 30.0 * i, 256.0, HAlign::Center),
        ScreenId::SingleNew => (320.0, 240.0 + 30.0 * i, 256.0, HAlign::Center),
        ScreenId::Difficulty => (180.0, 200.0 + 25.0 * i, 256.0, HAlign::Right),
        ScreenId::PauseOriginal | ScreenId::PauseServer | ScreenId::Cheats => {
            (320.0, 180.0 + 30.0 * i, 256.0, HAlign::Center)
        }
        // The in-game menu with one row more, in the same box.
        ScreenId::PauseHost | ScreenId::PauseServerLevels => {
            (320.0, 150.0 + 30.0 * i, 256.0, HAlign::Center)
        }
        // The original has no layout of its own for the game-over menu (T10-053): three rows in the in-game menu's box, centred on the box.
        ScreenId::GameOver => (320.0, 210.0 + 30.0 * i, 256.0, HAlign::Center),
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

/// Where a finger's stack of a screen's items may stand (T03-106): the highest and the lowest place, in canvas units,
/// and in how many columns it may be broken (one: it scrolls).
struct Room {
    highest: f32,
    bottom: f32,
    columns: usize,
}

/// The width of a column of the in-game menu's box when it is broken into two, canvas units: room for the longest English line.
const COLUMN_W: f32 = 640.0;

/// The widest a line in such a column may be, canvas units: what is left keeps it off the next column and the box's edge.
const COLUMN_TEXT_W: f32 = COLUMN_W - 40.0;

fn room(screen: ScreenId) -> Option<Room> {
    let (highest, bottom, columns) = match screen {
        // Under the logo and over the button bar, the way the original's list runs.
        ScreenId::Title => (285.0, 905.0, 1),
        ScreenId::SingleNew | ScreenId::SingleContinue => (262.0, 895.0, 1),
        // Under the caption and over the line that describes the choice.
        ScreenId::Difficulty => (222.0, 822.0, 1),
        // Inside the box, which widens for a second column.
        ScreenId::PauseOriginal
        | ScreenId::PauseHost
        | ScreenId::PauseServer
        | ScreenId::PauseServerLevels
        | ScreenId::Cheats
        | ScreenId::GameOver => (262.0, 818.0, 2),
        _ => return None,
    };
    Some(Room {
        highest,
        bottom,
        columns,
    })
}

/// How the items of `screen` stand for a finger: as tall as it needs, broken into columns or scrolled where they do not
/// fit. `None` without a finger, or for a screen the original lays out with no gadgets of its own.
pub(crate) fn finger_stack(screen: ScreenId) -> Option<Stack> {
    let room = room(screen)?;
    let first = spot(screen, 0)?;
    let count = items(screen).len();
    let top = (first.y - 16.0) * SY;
    Stack::for_finger(
        count,
        top,
        row_height(screen) * SY,
        room.highest,
        room.bottom,
        room.columns,
    )
}

/// Whether some items of `screen` are out of view for a finger, and how many rows are in view.
pub(crate) fn finger_window(screen: ScreenId) -> Option<(usize, usize)> {
    finger_stack(screen)
        .filter(Stack::scrolls)
        .map(|s| (s.rows, s.count))
}

/// The width of the in-game menu's box in the original's units: 338, wider with a finger that breaks the items into
/// columns.
fn box_width(screen: ScreenId) -> f32 {
    match finger_stack(screen) {
        Some(stack) if stack.columns > 1 => (stack.columns as f32 * COLUMN_W + 120.0) / SX,
        _ => 338.0,
    }
}

/// One item of an original screen as it stands: the anchor of its text, its pointer area, and whether it is in view.
struct Placed {
    spot: Spot,
    rect: Rect,
    shown: bool,
}

/// Item `index` of `screen` with `scroll` items scrolled off the top, `None` for a screen without the original's layout.
fn placed(screen: ScreenId, index: usize, scroll: usize) -> Option<Placed> {
    let mut spot = spot(screen, index)?;
    let base = Rect {
        x: (spot.x - spot.w / 2.0) * SX,
        y: (spot.y - 16.0) * SY,
        w: spot.w * SX,
        h: row_height(screen) * SY,
    };
    let Some(stack) = finger_stack(screen) else {
        return Some(Placed {
            spot,
            rect: base,
            shown: true,
        });
    };
    let first = stack.first(scroll);
    let Some((column, row)) = stack.cell(index, first) else {
        // Out of view: a line at the edge it went off, which nothing can press.
        let below = index > first;
        let edge = stack.top
            + if below {
                stack.rows as f32 * stack.pitch
            } else {
                0.0
            };
        return Some(Placed {
            spot,
            rect: Rect {
                y: edge,
                h: 0.0,
                ..base
            },
            shown: false,
        });
    };
    let mut rect = Rect {
        y: stack.top + row as f32 * stack.pitch,
        h: stack.pitch,
        ..base
    };
    if stack.columns > 1 {
        // Columns share the box, side by side around its middle.
        let middle =
            CANVAS_W / 2.0 + (column as f32 - (stack.columns as f32 - 1.0) / 2.0) * COLUMN_W;
        rect.x = middle - COLUMN_W / 2.0;
        rect.w = COLUMN_W;
        spot.x = middle / SX;
        spot.w = COLUMN_W / SX;
        spot.align = HAlign::Center;
    }
    // The text keeps its size and stands in the middle of the taller row.
    spot.y = (rect.y + (stack.pitch - base.h) / 2.0) / SY + 16.0;
    Some(Placed {
        spot,
        rect,
        shown: true,
    })
}

/// The pointer areas of an original screen's items, in canvas units.
pub(crate) fn item_rects(screen: ScreenId, scroll: usize) -> Option<Vec<Rect>> {
    spot(screen, 0)?;
    Some(
        (0..items(screen).len())
            .filter_map(|i| placed(screen, i, scroll))
            .map(|p| p.rect)
            .collect(),
    )
}

/// The "back" entry of the button bar, for the pointer: the screens below the main menu have one, and the boxes of the
/// in-game menu where Back leads anywhere.
pub(crate) fn back_rect(screen: ScreenId) -> Option<Rect> {
    let x = match screen {
        ScreenId::SingleNew | ScreenId::SingleContinue | ScreenId::Difficulty | ScreenId::About => {
            crate::side_actions::BAR_LEFT
        }
        ScreenId::PauseOriginal
        | ScreenId::PauseHost
        | ScreenId::PauseServer
        | ScreenId::PauseServerLevels
        | ScreenId::Cheats => 169.0,
        _ => return None,
    };
    Some(crate::side_actions::bar_back(x))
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

/// `rect` (given on the 640 by 480 screen) with its left and right edges moved out to those of `area`.
fn across(rect: Rect, area: Rect) -> Rect {
    Rect {
        x: area.x,
        w: area.w,
        ..rect
    }
}

/// The black, the tinted picture and the two bands behind a screen. `area` is what the window shows
/// (`ScreenMetrics::visible_area`): on a wide window the black, the picture and the bands run out to the
/// window's edges instead of leaving bars.
fn background(out: &mut HudFrame, area: Rect, tint: Color) {
    out.quad(area, rgb(0, 0, 0));
    let picture = across(stretched(0.0, 97.0, 640.0, 305.0), area);
    image(out, MenuImage::Background, picture, tint);
    let upper = across(stretched(0.0, 0.0, 640.0, 150.0), area);
    image(out, MenuImage::UpperBar, upper, WHITE);
    let lower = across(stretched(0.0, 352.0, 640.0, 128.0), area);
    image(out, MenuImage::LowerBar, lower, WHITE);
    // Above and below the reference area (a 4:3 window, a smaller menu size: T10-057) the bars go on with their outermost line.
    let strip = |y: f32, h: f32| Rect {
        x: area.x,
        y,
        w: area.w,
        h,
    };
    if area.y < 0.0 {
        let edge = [0.0, EDGE_V, 1.0, EDGE_V];
        out.image_uv(
            HudImage::Menu(MenuImage::UpperBar),
            strip(area.y, -area.y),
            edge,
            WHITE,
        );
    }
    let below = area.y + area.h - CANVAS_H;
    if below > 0.0 {
        let edge = [0.0, 1.0 - EDGE_V, 1.0, 1.0 - EDGE_V];
        out.image_uv(
            HudImage::Menu(MenuImage::LowerBar),
            strip(CANVAS_H, below),
            edge,
            WHITE,
        );
    }
}

/// How far into a bar's picture its outermost line is read, as a share of its height.
const EDGE_V: f32 = 0.01;

/// The box of the in-game menu and of the popups (`CMGInGameMenuBackground`): `width` by 256 units around the middle of the screen, two rounded sides (a
/// quarter as wide as high) and the tile between.
fn menu_box(out: &mut HudFrame, width: f32) {
    let (top, height) = (112.0 * SY, 256.0 * SY);
    let (left, width) = ((320.0 - width / 2.0) * SX, width * SX);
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

/// How high a slider's and a key's box is, in the original's units.
const BOX_H: f32 = 14.0;

/// The ticks along a slider's box: `mg_ctMarkers` of every slider of the original's menu layouts.
const SLIDER_TICKS: u8 = 9;
/// How high a key's box is, in the original's units: room for the line in it.
const KEY_BOX_H: f32 = 18.0;

/// A box of the `textbox_*` pictures from `left` over `width`, `high` units around the height `middle`: two rounded ends, each
/// half as wide as the box is high, and the tile between; `corner` and `tile` are the plain or the filled pair.
fn text_box(
    out: &mut HudFrame,
    [corner, tile]: [MenuImage; 2],
    left: f32,
    width: f32,
    middle: f32,
    high: f32,
) {
    let height = high * SY;
    let end = (height / 2.0).min(width / 2.0);
    let part = |x: f32, w: f32| Rect {
        x,
        y: middle - height / 2.0,
        w,
        h: height,
    };
    image(out, corner, part(left, end), WHITE);
    image(out, tile, part(left + end, width - 2.0 * end), WHITE);
    out.image_uv(
        HudImage::Menu(corner),
        part(left + width - end, end),
        [1.0, 0.0, 0.0, 1.0],
        WHITE,
    );
}

/// A slider along `track`: its box, the box filled as far as `fraction` and the ticks, evenly spaced. The end of
/// the filled part is where a press on the track sets that value.
fn slider(out: &mut HudFrame, track: Rect, fraction: f32) {
    let middle = track.y + track.h / 2.0;
    text_box(
        out,
        [MenuImage::TextBoxCorner, MenuImage::TextBoxTile],
        track.x,
        track.w,
        middle,
        BOX_H,
    );
    let filled = track.w * fraction;
    if filled > 0.0 {
        let fill = [MenuImage::TextBoxCornerFill, MenuImage::TextBoxTileFill];
        text_box(out, fill, track.x, filled, middle, BOX_H);
    }
    let (w, h) = (4.0 * SX, BOX_H * SY);
    for n in 1..=SLIDER_TICKS {
        let at = track.x + track.w * f32::from(n) / f32::from(SLIDER_TICKS + 1);
        let tick = Rect {
            x: at - w / 2.0,
            y: middle - h / 2.0,
            w,
            h,
        };
        image(out, MenuImage::BarMarker, tick, WHITE);
    }
}

/// The menus' fonts.
pub struct MenuSkin {
    zurich: BitmapFont,
    verdana: BitmapFont,
    /// What the window shows, in canvas units (the 1920 by 1080 reference area until the host says).
    area: std::cell::Cell<Rect>,
    /// The translations the menus' texts are looked up in ([`MenuSkin::set_strings`]).
    strings: StringTable,
    /// The player has a pad in his hands: the button bar shows its buttons ([`MenuSkin::set_pad`]).
    pad: std::cell::Cell<bool>,
}

impl MenuSkin {
    /// A skin with `SeriousZurich_HD` and `SeriousVerdana_MENU`, drawn from [`MenuImage::ZurichFont`] and
    /// [`MenuImage::VerdanaFont`].
    pub fn new(zurich: BitmapFont, verdana: BitmapFont) -> MenuSkin {
        MenuSkin {
            strings: StringTable::new(),
            pad: std::cell::Cell::new(false),
            zurich,
            verdana,
            area: std::cell::Cell::new(Rect {
                x: 0.0,
                y: 0.0,
                w: CANVAS_W,
                h: CANVAS_H,
            }),
        }
    }

    /// Tell the skin what the window shows (`ScreenMetrics::visible_area`), so the backgrounds fill it. A window
    /// that shows less than the reference area is read as showing the reference area.
    pub fn set_visible_area(&self, area: Rect) {
        // A hair short is rounding (1024x768 comes out a fraction under 1920 wide), not a smaller window.
        const SLACK: f32 = 0.5;
        let ok = area.x <= SLACK
            && area.y <= SLACK
            && area.x + area.w >= CANVAS_W - SLACK
            && area.y + area.h >= CANVAS_H - SLACK;
        self.area.set(if ok {
            area
        } else {
            Rect {
                x: 0.0,
                y: 0.0,
                w: CANVAS_W,
                h: CANVAS_H,
            }
        });
    }

    /// One line with the originals' black drop shadow. `at` is the top, `height` the line's height, both in
    /// canvas units; a line wider than `room` is shrunk to it about its middle.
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
        let (height, up) = out.menu_line(height);
        let mut at = Vec2 {
            x: at.x,
            y: at.y - up,
        };
        let mut k = height / font.line_height().max(1) as f32;
        let width = font.width(text) as f32 * k;
        if width > room && room > 0.0 {
            k *= room / width;
            at.y += height * (1.0 - room / width) / 2.0;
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
    /// A list page's caption, top left, shrunk to end before the logo at 398 units.
    fn page_caption(out: &mut HudFrame, font: &BitmapFont, caption: &str) {
        let at = Vec2 {
            x: 54.5 * SX,
            y: 70.5 * SY,
        };
        let height = font.line_height() as f32 * ZURICH_SCALE * SY;
        let (left, room) = (HAlign::Left, 340.0 * SX);
        Self::line(out, font, caption, at, height, left, WHITE, room);
    }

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

    /// The mark that says a list goes on above ("^") or below ("v") what is in view, at the place of a small text whose top
    /// is `y`. For a finger it is large (`finger::mark`), around the same middle.
    pub(crate) fn more_mark(
        out: &mut HudFrame,
        verdana: &BitmapFont,
        mark: &str,
        x: f32,
        y: f32,
        align: HAlign,
    ) {
        let small = DESCRIPTION_SCALE * 0.8;
        let scale = finger::mark(small);
        let y = y - verdana.line_height() as f32 * (scale - small) / 2.0;
        Self::text(out, verdana, scale, mark, x, y, align, PALE_BLUE);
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

    /// The translations the menus are written with; without them they read English.
    pub fn set_strings(&mut self, strings: StringTable) {
        self.strings = strings;
    }

    /// A button of the panel in the language in force; "Apply (3)" keeps its count.
    fn button_word(&self, label: &str) -> String {
        match label.split_once(" (") {
            Some(("Apply", count)) => format!("{} ({count}", self.say("Panel", "Apply")),
            _ => self.say("Panel", label).into_owned(),
        }
    }

    /// The question that counts down while a new display mode waits to be kept, in the language in force: its seconds are put back into the
    /// translated sentence.
    fn kept_prompt(&self, prompt: &str) -> String {
        const BEFORE: &str = "Keep these settings? Reverting in ";
        match prompt
            .strip_prefix(BEFORE)
            .and_then(|p| p.strip_suffix(" s"))
        {
            Some(seconds) => self
                .say("Panel", "Keep these settings? Reverting in {n} s")
                .replace("{n}", seconds),
            None => self.say("Panel", prompt).into_owned(),
        }
    }

    /// A text of the screen `page` in the language in force.
    fn say<'a>(&self, page: &str, text: &'a str) -> Cow<'a, str> {
        let text = self.in_hand(text);
        crate::pad_words::of_line(text, menu_text(&self.strings, page, text))
    }

    /// Draw `menu`'s screen into `out` (canvas units, appended) with the original's layout. `false`, and
    /// nothing drawn, for a screen without one: give its [`DrawList`] to [`MenuSkin::draw_list`].
    pub fn draw(&self, menu: &Menu, time: f32, out: &mut HudFrame) -> bool {
        if menu.is_original()
            && let Some(panel) = menu.options_panel()
        {
            self.draw_options(&panel.view(), time, out);
            return true;
        }
        let screen = menu.screen();
        if spot(screen, 0).is_none() && screen != ScreenId::About {
            return false;
        }
        let zurich = &self.zurich;
        let verdana = &self.verdana;
        match screen {
            ScreenId::Title => {
                background(out, self.area.get(), MAIN_TINT);
                let logo = shaped(40.0, 20.0, 300.0, 100.0);
                image(out, MenuImage::Logo, logo, WHITE);
                let sam = shaped(50.0, 70.0, 250.0, 332.0);
                image(out, MenuImage::Sam, sam, WHITE);
            }
            ScreenId::PauseOriginal
            | ScreenId::PauseHost
            | ScreenId::PauseServer
            | ScreenId::PauseServerLevels
            | ScreenId::GameOver
            | ScreenId::Cheats => {
                background(out, self.area.get(), UNDERLAY_TINT);
                menu_box(out, box_width(screen));
            }
            _ => {
                background(out, self.area.get(), UNDERLAY_TINT);
                let logo = shaped(370.0, 15.0, 225.0, 75.0);
                image(out, MenuImage::Logo, logo, WHITE);
                let caption = match screen {
                    ScreenId::Difficulty => "SELECT DIFFICULTY",
                    ScreenId::About => "ABOUT",
                    _ => "SINGLEPLAY",
                };
                let page = page_of(screen);
                let caption = self.say(page, caption);
                Self::page_caption(out, zurich, &caption);
                if screen == ScreenId::About {
                    self.draw_about_text(out);
                }
            }
        }

        // Under a question nothing but its buttons has the focus.
        let focused = menu.focused().filter(|_| menu.question().is_none());
        let scale = if screen == ScreenId::Title {
            MAIN_MENU_SCALE
        } else {
            ZURICH_SCALE
        };
        let height = zurich.line_height() as f32 * scale * SY;
        // Side by side, the longest line of a language may be wider than its column: then all of them are smaller (T10-215).
        let (fit, room) = if finger_stack(screen).is_some_and(|stack| stack.columns > 1) {
            let longest = (items(screen).iter())
                .filter_map(|item| match item {
                    Item::Button { label, .. } => Some(self.say(page_of(screen), label)),
                    _ => None,
                })
                .map(|label| zurich.width(&label))
                .max()
                .unwrap_or(0);
            let width = longest as f32 * scale * SY * out.menu_grow(height);
            ((COLUMN_TEXT_W / width.max(1.0)).min(1.0), COLUMN_TEXT_W)
        } else {
            (1.0, CANVAS_W)
        };
        for (i, item) in items(screen).iter().enumerate() {
            let (Item::Button { label, .. }, Some(placed)) =
                (item, placed(screen, i, menu.scroll()))
            else {
                continue;
            };
            if !placed.shown {
                continue;
            }
            let s = placed.spot;
            let x = match s.align {
                HAlign::Left => s.x - s.w / 2.0,
                HAlign::Center => s.x,
                HAlign::Right => s.x + s.w / 2.0,
            };
            let color = if focused == Some(i) {
                focus_color(time)
            } else {
                IDLE_TEXT
            };
            let label = self.say(page_of(screen), label);
            // A smaller line keeps its middle.
            let at = Vec2 {
                x: x * SX,
                y: (s.y - 16.0) * SY + height * (1.0 - fit) / 2.0,
            };
            Self::line(out, zurich, &label, at, height * fit, s.align, color, room);
        }

        // A list that does not fit a finger's rows says so: more of it is above or below.
        if let Some((rows, count)) = finger_window(screen)
            && let Some(stack) = finger_stack(screen)
        {
            let first = stack.first(menu.scroll());
            // Right of the first and the last line in view, where nothing else is.
            let mark = |text: &str, row: usize, out: &mut HudFrame| {
                let middle = stack.top + (row as f32 + 0.5) * stack.pitch;
                Self::more_mark(out, verdana, text, 603.0, middle / SY - 10.0, HAlign::Left);
            };
            if first > 0 {
                mark("^", 0, out);
            }
            if first + rows < count {
                mark("v", rows - 1, out);
            }
        }

        if screen == ScreenId::Difficulty
            && let Some(focus) = focused.filter(|&f| f < DIFFICULTY_TEXT.len())
        {
            let head = shaped(343.0, 164.1, 130.0, 180.0);
            image(out, MenuImage::Difficulty(focus as u8), head, WHITE);
            let text = self.say("SelectDifficulty", DIFFICULTY_TEXT[focus]);
            let (middle, desc) = (HAlign::Center, DESCRIPTION_SCALE);
            Self::text(out, verdana, desc, &text, 320.0, 368.0, middle, PALE_BLUE);
        }

        // The button bar: what Enter and Escape do.
        let boxed = matches!(
            screen,
            ScreenId::PauseOriginal
                | ScreenId::PauseHost
                | ScreenId::PauseServer
                | ScreenId::PauseServerLevels
                | ScreenId::GameOver
                | ScreenId::Cheats
        );
        let right = if boxed { 465.0 } else { 591.5 };
        self.draw_choose(page_of(screen), "select", right, out);
        // The game-over menu is the bottom of its stack: Escape has nowhere to go back to.
        if !matches!(screen, ScreenId::Title | ScreenId::GameOver) {
            let left = if boxed { 175.0 } else { 54.5 };
            self.draw_back(page_of(screen), "back", left, out);
        }
        if screen == ScreenId::Difficulty {
            self.draw_side(page_of(screen), Side::First, "F1 settings", out);
        }
        if let Some(question) = menu.question() {
            self.draw_question(&question, time, out);
        }
        true
    }

    /// The options screen in the original's look (T10-050): the background and caption of its list screens, the tabs and the rows as list items with the focus
    /// strip, the buttons and the button bar. The positions are those of `view` (`OptionsPanel::set_original`), which the pointer uses too.
    pub fn draw_options(&self, view: &OptionsView, time: f32, out: &mut HudFrame) {
        let (zurich, verdana) = (&self.zurich, &self.verdana);
        background(out, self.area.get(), UNDERLAY_TINT);
        image(
            out,
            MenuImage::Logo,
            shaped(370.0, 15.0, 225.0, 75.0),
            WHITE,
        );
        // The hub's caption is the original's `OPTIONS`; a page's title was said when the page was built (T10-195).
        let caption = if view.caption.is_empty() {
            self.say("Options", "OPTIONS")
        } else {
            self.say("Options", view.caption.as_str())
        };
        Self::page_caption(out, zurich, &caption);

        let pulse = focus_color(time);
        // The links of the hub: the main menu's way, centred text and the focused one pulsing, without a strip.
        for entry in &view.entries {
            let color = if entry.focused { pulse } else { IDLE_TEXT };
            let centre = HAlign::Center;
            // A link taller than the original's (a finger) keeps its words in the middle.
            let top = (entry.rect.y + (entry.rect.h - 25.0 * SY) / 2.0) / SY;
            Self::text(
                out,
                zurich,
                ZURICH_SCALE,
                &entry.label,
                320.0,
                top,
                centre,
                color,
            );
        }
        let text_height = 15.0 * SY;
        let top = |r: Rect| Vec2 {
            x: 0.0,
            y: r.y + (r.h - text_height) / 2.0,
        };
        let put = |out: &mut HudFrame,
                   s: &str,
                   r: Rect,
                   x: f32,
                   align: HAlign,
                   color: Color,
                   room: f32| {
            let at = Vec2 { x, y: top(r).y };
            Self::line(out, zurich, s, at, text_height, align, color, room);
        };

        for tab in &view.tabs {
            let r = tab.rect;
            if tab.focused {
                Self::highlight(out, r);
            }
            let color = match (tab.current, tab.focused) {
                (true, true) => pulse,
                (true, false) => WHITE,
                _ => IDLE_TEXT,
            };
            put(
                out,
                &tab.name,
                r,
                r.x + r.w / 2.0,
                HAlign::Center,
                color,
                r.w - 8.0 * SX,
            );
            if tab.current {
                let bar = Rect {
                    x: r.x + 6.0 * SX,
                    y: r.y + r.h - 1.5 * SY,
                    w: r.w - 12.0 * SX,
                    h: 1.5 * SY,
                };
                out.quad(bar, Color([1.0, 1.0, 1.0, 0.6]));
            }
        }

        for row in &view.rows {
            let r = row.rect;
            if row.focused {
                Self::highlight(out, r);
            }
            let label_color = if row.focused { pulse } else { IDLE_TEXT };
            put(
                out,
                &row.label,
                r,
                r.x + 8.0 * SX,
                HAlign::Left,
                label_color,
                // A slider's track starts at 0.42 of the row; a translated caption is shrunk to end before it.
                if row.fraction.is_some() {
                    r.w * 0.42 - 12.0 * SX
                } else {
                    r.w * 0.45
                },
            );
            if let Some(fraction) = row.fraction {
                let track = Rect {
                    x: r.x + r.w * 0.42,
                    w: r.w * 0.2,
                    ..r
                };
                slider(out, track, fraction);
            }
            if row.key {
                text_box(
                    out,
                    [MenuImage::TextBoxCorner, MenuImage::TextBoxTile],
                    r.x + r.w * 0.68,
                    r.w * 0.24,
                    r.y + r.h / 2.0,
                    KEY_BOX_H,
                );
            }
            let value_color = if row.waiting {
                WHITE
            } else if row.changed {
                PENDING_TEXT
            } else {
                PALE_BLUE
            };
            let centre = r.x + r.w * 0.80;
            // What a row says while it waits for a key is ours to translate; a value is the settings' own word.
            let value = if row.waiting {
                self.say("Panel", &row.value)
            } else {
                row.value.as_str().into()
            };
            put(
                out,
                &value,
                r,
                centre,
                HAlign::Center,
                value_color,
                // The names in a key's box stay off its edges.
                if row.key {
                    r.w * 0.24 - 8.0 * SX
                } else {
                    r.w * 0.24
                },
            );
            if row.can_decrease {
                put(
                    out,
                    "<",
                    r,
                    r.x + r.w * 0.67,
                    HAlign::Center,
                    label_color,
                    r.w,
                );
            }
            if row.can_increase {
                put(
                    out,
                    ">",
                    r,
                    r.x + r.w * 0.93,
                    HAlign::Center,
                    label_color,
                    r.w,
                );
            }
        }
        // Rows above or below the ones shown.
        let (arrow_x, small) = (587.0, DESCRIPTION_SCALE * 0.8);
        // (At the first and the last row shown: the original's rows are 22 units apart from 124.)
        if view.more_above {
            let y = view
                .rows
                .first()
                .map_or(124.0 * SY, |r| finger::mark_top(r.rect, 10.0 * SY))
                / SY;
            Self::more_mark(out, verdana, "^", arrow_x, y, HAlign::Left);
        }
        if view.more_below {
            let y = view
                .rows
                .last()
                .map_or(124.0 * SY, |r| finger::mark_top(r.rect, 10.0 * SY))
                / SY;
            Self::more_mark(out, verdana, "v", arrow_x, y, HAlign::Left);
        }

        for button in &view.buttons {
            let r = button.rect;
            if button.focused {
                Self::highlight(out, r);
            }
            let color = if button.focused { pulse } else { IDLE_TEXT };
            put(
                out,
                &self.button_word(&button.label),
                r,
                r.x + r.w / 2.0,
                HAlign::Center,
                color,
                r.w,
            );
        }
        let at = Vec2 {
            x: CANVAS_W / 2.0,
            y: 390.0 * SY,
        };
        let height = verdana.line_height() as f32 * DESCRIPTION_SCALE * 0.8 * SY;
        let center = HAlign::Center;
        Self::line(
            out,
            verdana,
            &self.say("Panel", view.hint),
            at,
            height,
            center,
            PALE_BLUE,
            CANVAS_W * 0.92,
        );

        // The button bar.
        self.draw_choose("Options", "select", 591.5, out);
        self.draw_back("Options", "back", 54.5, out);

        if let Some(prompt) = &view.confirm {
            out.quad(self.area.get(), Color([0.0, 0.0, 0.0, 0.6]));
            let panel = stretched(120.0, 170.0, 400.0, 130.0);
            out.quad(panel, Color([0.0, 0.0, 0.0, 0.85]));
            let middle = HAlign::Center;
            Self::text(
                out,
                zurich,
                ZURICH_SCALE * 0.8,
                &self.kept_prompt(prompt),
                320.0,
                200.0,
                middle,
                WHITE,
            );
            let help = self.say("Panel", "Enter keeps them, Esc goes back to the old ones.");
            Self::text(out, verdana, small, &help, 320.0, 238.0, middle, PALE_BLUE);
            for (rect, label) in view.confirm_buttons.into_iter().zip(["YES", "NO"]) {
                self.draw_popup_button(rect, &self.say("Popup", label), false, time, out);
            }
        }
        if let Some(question) = &view.question {
            self.draw_question(question, time, out);
        }
    }

    /// Draw any other screen's `list` in the menus' look (canvas units, appended): the background, the list's
    /// rows with the focus strip, and its text in the game's fonts where the list has it.
    pub fn draw_list(&self, list: &DrawList, out: &mut HudFrame) {
        background(out, self.area.get(), UNDERLAY_TINT);
        for quad in &list.quads {
            if quad.color == theme::FOCUSED {
                Self::highlight(out, quad.rect);
            } else if quad.color == theme::IDLE {
                out.quad(quad.rect, Color([0.0, 0.0, 0.0, 0.35]));
            } else {
                out.quad(quad.rect, quad.color);
            }
        }
        for picture in &list.pictures {
            image(out, picture.image, picture.rect, picture.tint);
        }
        let titles = list.titles.iter().map(|run| (run, true));
        for (run, title) in list.texts.iter().map(|run| (run, false)).chain(titles) {
            const MARGIN: f32 = 24.0;
            // The list's size is that of the fallback font, whose line is a quarter higher.
            let height = run.size * 1.25;
            let font = if title || run.size >= 48.0 {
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
            Self::run_text(out, font, run, height, align, room);
        }
    }

    /// One [`TextRun`] in a bitmap font, `height` canvas units a line and no wider than `room`: broken into
    /// lines when it asks to be, its spans in their colours. A letter the font does not have is drawn as the
    /// font's glyph 0, which is blank in the game's fonts.
    fn run_text(
        out: &mut HudFrame,
        font: &BitmapFont,
        run: &TextRun,
        height: f32,
        align: HAlign,
        room: f32,
    ) {
        let text = run.text.as_ref();
        // `line` scales a line without spans itself; this is the size of the others and of the line spacing.
        let authored = height;
        let (height, up) = out.menu_line(height);
        let k = height / font.line_height().max(1) as f32;
        let mut lines = Vec::new();
        match run.wrap {
            Some(wrap) if k > 0.0 => {
                let texels = (wrap.min(room) / k) as i32;
                font.wrap(text, texels, |line| lines.push(line));
            }
            _ => lines.push(text),
        }
        for (i, line) in lines.into_iter().enumerate() {
            let at = Vec2 {
                x: run.pos.x,
                y: run.pos.y + i as f32 * height,
            };
            if run.spans.is_empty() {
                // Placed so that `line` puts it where this loop's spacing wants it.
                let at = Vec2 {
                    x: at.x,
                    y: at.y + (height - authored) / 2.0 - up,
                };
                Self::line(out, font, line, at, authored, align, run.color, room);
                continue;
            }
            let width = font.width(line) as f32 * k;
            let k = if width > room && room > 0.0 {
                k * room / width
            } else {
                k
            };
            let width = font.width(line) as f32 * k;
            let left = match align {
                HAlign::Left => at.x,
                HAlign::Center => at.x - width / 2.0,
                HAlign::Right => at.x - width,
            };
            let at = Vec2 {
                x: at.x,
                y: at.y - up,
            };
            let shadow = Vec2 {
                x: at.x + height * 0.06,
                y: at.y + height * 0.06,
            };
            let black = Color([0.0, 0.0, 0.0, run.color.0[3]]);
            font.draw_line(out, line, shadow, k, align, black);
            // Where the line, a slice of the text, begins in it.
            let start = (line.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
            let mut piece_start = 0usize;
            let mut pen = 0i32;
            for (piece, color) in run.pieces() {
                let from = start.max(piece_start);
                let to = (start + line.len()).min(piece_start + piece.len());
                piece_start += piece.len();
                if from >= to {
                    continue;
                }
                let part = &text[from..to];
                let place = Vec2 {
                    x: left + pen as f32 * k,
                    y: at.y,
                };
                font.draw_line(out, part, place, k, HAlign::Left, color);
                pen += font.width(part);
            }
        }
    }

    /// The height of a line of `font`, canvas units.
    pub fn layout_line(&self, font: LayoutFont) -> f32 {
        let (font, scale) = self.layout_font(font);
        font.line_height() as f32 * scale * SY
    }

    fn layout_font(&self, font: LayoutFont) -> (&BitmapFont, f32) {
        match font {
            LayoutFont::Zurich => (&self.zurich, ZURICH_SCALE),
            LayoutFont::Verdana => (&self.verdana, VERDANA_SCALE),
            LayoutFont::VerdanaLarge => (&self.verdana, DESCRIPTION_SCALE),
        }
    }

    /// One line of text as a label of the menus' layouts has it, for a screen that places its own (the loading
    /// screen): in the box `room` (canvas units), at its top or (`middle`) in the middle of its height.
    #[allow(clippy::too_many_arguments)]
    pub fn label(
        &self,
        text: &str,
        font: LayoutFont,
        room: Rect,
        align: HAlign,
        middle: bool,
        color: Color,
        out: &mut HudFrame,
    ) {
        let height = self.layout_line(font);
        let at = Vec2 {
            x: match align {
                HAlign::Left => room.x,
                HAlign::Center => room.x + room.w / 2.0,
                HAlign::Right => room.x + room.w,
            },
            y: room.y + if middle { (room.h - height) / 2.0 } else { 0.0 },
        };
        let font = self.layout_font(font).0;
        Self::line(out, font, text, at, height, align, color, room.w);
    }

    /// `text` broken into the lines that fit `room` canvas units in the menus' small font at `height`.
    pub fn small_lines(&self, text: &str, room: f32, height: f32) -> Vec<String> {
        let texels = room / height * self.verdana.line_height().max(1) as f32;
        let mut lines = Vec::new();
        (self.verdana).wrap(text, texels as i32, |line: &str| {
            lines.push(line.to_string())
        });
        lines
    }

    /// One line of the menus' small font `height` canvas units high, starting at `at`, no wider than `room`.
    #[allow(clippy::too_many_arguments)]
    pub fn small_line(
        &self,
        text: &str,
        at: Vec2,
        height: f32,
        color: Color,
        room: f32,
        out: &mut HudFrame,
    ) {
        let (font, align) = (&self.verdana, HAlign::Left);
        Self::line(out, font, text, at, height, align, color, room);
    }
}

#[path = "menu_skin_about.rs"]
mod about;
#[path = "menu_skin_bar.rs"]
mod bar;
#[path = "menu_skin_coop.rs"]
mod coop;
#[path = "menu_skin_lists.rs"]
mod lists;
#[path = "menu_skin_mods.rs"]
pub mod mods;
#[path = "menu_skin_profiles.rs"]
mod profiles;
#[path = "menu_skin_question.rs"]
mod question;
#[path = "menu_skin_slots.rs"]
mod slots;

#[path = "menu_skin_statistics.rs"]
mod statistics;

#[cfg(test)]
#[path = "menu_skin_tests.rs"]
mod tests;
