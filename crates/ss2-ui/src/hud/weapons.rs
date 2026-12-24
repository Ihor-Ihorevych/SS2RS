//! The weapon list (T09-185, T09-186): the original's horizontal list at the top of the screen, its default, and
//! the vertical list of the profile option "weapons list" at the right edge.
//!
//! The numbers of the horizontal list are those of `SHorizontalWeaponsListHudElementParams`
//! (`docs/re/hud-classes-params.md`); how they are put together follows the original's drawing. Nine columns, one
//! per number key: a half-transparent number strip, then up to two weapons, each a frame with its icon and an
//! ammunition gauge. A weapon that cannot fire is drawn grey. The chosen weapon and the number last pressed glow.
//! The list comes and goes without a fade.
//!
//! The vertical list (`SWeaponsListHudElementParams`) is one frame per owned weapon in a single column, centred on
//! its position, the strongest weapon at the bottom (the order the original draws them in); the same frame, icon
//! and ammunition gauge, but no numbers, and the gauge sits at the frame's right.
//!
//! **Chosen:** the original stretches its 640 x 480 canvas over the screen; here the whole list keeps its
//! proportions and stays centred on a wide screen as it is on a 4:3 one.

use std::borrow::Cow;

use crate::draw::Color;
use crate::geometry::{Rect, Vec2};

use super::frame::{HudCmd, HudFrame, HudImage};
use super::text::{COUNT_BUF, HAlign, format_count};
use super::{HUD_W, HudMetrics, HudResources};

/// The number of columns, one per number key `1` to `9`.
pub const WEAPON_COLUMNS: usize = 9;

/// One weapon of the list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListedWeapon {
    /// Its `WeaponIndex`, which names its icon.
    pub weapon: u8,
    /// Whether it can fire; `false` draws it grey.
    pub usable: bool,
    /// Its ammunition from 0 to 1 of the most carried; `None` for a weapon without ammunition (no gauge).
    pub ammo: Option<f32>,
}

/// The weapon list as the HUD shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeaponListShown {
    /// The weapons of each number key, top row first.
    pub columns: [[Option<ListedWeapon>; 2]; WEAPON_COLUMNS],
    /// The `WeaponIndex` of the chosen weapon.
    pub selected: u8,
    /// The number key last pressed, `1` to `9`.
    pub pressed: Option<u8>,
    /// `Some`: the profile option "weapons list" is `VERTICAL`; this is the list's weapons, the strongest first
    /// (`None` entries trail), drawn instead of the columns.
    pub vertical: Option<[Option<ListedWeapon>; VERTICAL_ROWS]>,
}

/// The most weapons the vertical list can hold: every weapon but the combo entry.
pub const VERTICAL_ROWS: usize = 16;

/// `hep_vPosition`.
pub(super) const POSITION: (f32, f32) = (40.0, 5.0);
/// `hep_vPosition` of the vertical list.
pub(super) const VERTICAL_POSITION: (f32, f32) = (580.0, 220.0);
/// `wlhep_fWidth`.
const VERTICAL_WIDTH: f32 = 80.0;
/// `wlhep_fStretchY`.
const VERTICAL_STRETCH: f32 = 0.8;
/// `wlhep_fWeaponOffsetX`: the icon's centre from the list's centre.
const VERTICAL_ICON_X: f32 = -7.16;
/// `wlhep_fQuantityOffsetX`: the gauge's centre from the list's centre.
const VERTICAL_GAUGE_X: f32 = 27.0;
/// `hwlhep_fBarOffsetX`: from one column to the next.
const COLUMN_STEP: f32 = 59.0;
/// `hwlhep_fWidth`.
const WIDTH: f32 = 60.0;
/// `hwlhep_fStretchY`: the frame's height in pictures' texels, and the icons' stretch.
const STRETCH: f32 = 0.7;
/// `hwlhep_fNumberBarStretch`: the number strip's height as a share of a weapon frame's.
const NUMBER_BAR: f32 = 0.458;
/// `hwlhep_fWeaponOffsetX`: the icon's centre.
const ICON_X: f32 = 27.0;
/// `hwlhep_fQuantityOffsetX`: the gauge's centre.
const GAUGE_X: f32 = 52.0;
/// `hwlhep_fTextOffset`.
const TEXT: (f32, f32) = (27.0, -0.56);
/// The height of the numbers, canvas units.
const NUMBER_HEIGHT: f32 = 10.0;
/// The numbers' colour.
const NUMBER_COLOR: Color = Color([1.0, 216.0 / 255.0, 0.0, 1.0]);
/// The number strip is half transparent.
const NUMBER_STRIP: Color = Color([1.0, 1.0, 1.0, 128.0 / 255.0]);
const USABLE: Color = Color([1.0, 1.0, 1.0, 1.0]);
const UNUSABLE: Color = Color([127.0 / 255.0, 127.0 / 255.0, 127.0 / 255.0, 1.0]);

/// Where list coordinates land: the canvas point `anchor` is at the window pixel `origin`, and one scale serves
/// both axes (so a list keeps its proportions on any screen).
struct Place<'a> {
    m: &'a HudMetrics,
    origin: Vec2,
    anchor: (f32, f32),
}

impl<'a> Place<'a> {
    /// The horizontal list: centred like the 4:3 canvas.
    fn centred_on_canvas(m: &'a HudMetrics) -> Self {
        Self {
            m,
            origin: Vec2 {
                x: m.area.x + m.area.w / 2.0,
                y: m.point(0.0, POSITION.1).y,
            },
            anchor: (HUD_W / 2.0, POSITION.1),
        }
    }

    /// The vertical list: its position stays where the canvas puts it, at the right edge on any screen.
    fn at_canvas_point(m: &'a HudMetrics, at: (f32, f32)) -> Self {
        Self {
            m,
            origin: m.point(at.0, at.1),
            anchor: at,
        }
    }

    fn x(&self, x: f32) -> f32 {
        self.origin.x + self.m.len(x - self.anchor.0)
    }

    fn y(&self, y: f32) -> f32 {
        self.origin.y + self.m.len(y - self.anchor.1)
    }

    /// A picture of `w` by `h` centred on `(x, y)`; a negative `w` mirrors it.
    fn centred(
        &self,
        out: &mut HudFrame,
        image: HudImage,
        at: (f32, f32),
        size: (f32, f32),
        tint: Color,
    ) {
        let (w, h) = (size.0.abs(), size.1);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let uv = if size.0 < 0.0 {
            [1.0, 0.0, 0.0, 1.0]
        } else {
            [0.0, 0.0, 1.0, 1.0]
        };
        out.image_uv(
            image,
            Rect {
                x: self.x(at.0 - w / 2.0),
                y: self.y(at.1 - h / 2.0),
                w: self.m.len(w),
                h: self.m.len(h),
            },
            uv,
            tint,
        );
    }

    /// A frame of `width` from `left`: an end, the stretched middle and the end mirrored.
    #[allow(clippy::too_many_arguments)]
    fn frame(
        &self,
        out: &mut HudFrame,
        (corner, tile): (HudImage, HudImage),
        left: f32,
        width: f32,
        y: f32,
        h: f32,
        cap: f32,
        tint: Color,
    ) {
        self.centred(out, corner, (left + cap / 2.0, y), (cap, h), tint);
        let middle = (width - 2.0 * cap).max(0.0);
        self.centred(out, tile, (left + width / 2.0, y), (middle, h), tint);
        self.centred(out, corner, (left + width - cap / 2.0, y), (-cap, h), tint);
    }
}

/// Draw `list` into `out`. Nothing is drawn when the frame's picture did not load.
pub(super) fn draw(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    list: &WeaponListShown,
) {
    let Some((cap_w, cap_h)) = (res.image_size)(HudImage::WeaponBarCorner) else {
        return;
    };
    let (cap, h) = (cap_w as f32, cap_h as f32 * STRETCH);
    let strip = h * NUMBER_BAR;
    if let Some(rows) = &list.vertical {
        draw_vertical(m, res, out, rows, list.selected);
        return;
    }
    // Centred on the canvas, so it shrinks towards the middle.
    let m = &m.anchored((HUD_W / 2.0, POSITION.1));
    let place = Place::centred_on_canvas(m);
    let strip_y = POSITION.1 + strip / 2.0;
    let row_y = |row: usize| POSITION.1 + strip + h * (row as f32 + 0.5);
    let left_of = |column: usize| POSITION.0 + column as f32 * COLUMN_STEP;
    let mut chosen = None;

    for (column, weapons) in list.columns.iter().enumerate() {
        let left = left_of(column);
        place.frame(
            out,
            (HudImage::WeaponNumberCorner, HudImage::WeaponNumberTile),
            left,
            WIDTH,
            strip_y,
            strip,
            cap,
            NUMBER_STRIP,
        );
        number(
            &place,
            res,
            out,
            column + 1,
            (left + TEXT.0, POSITION.1 + TEXT.1),
        );
        for (row, entry) in weapons.iter().enumerate() {
            let Some(entry) = entry else {
                continue;
            };
            let tint = if entry.usable { USABLE } else { UNUSABLE };
            let y = row_y(row);
            place.frame(
                out,
                (HudImage::WeaponBarCorner, HudImage::WeaponBarTile),
                left,
                WIDTH,
                y,
                h,
                cap,
                tint,
            );
            let icon = HudImage::WeaponIcon(entry.weapon);
            if let Some((w, tall)) = (res.image_size)(icon) {
                // The larger pictures are drawn at half the share.
                let share = if w >= 255 { 0.2 } else { 0.4 } * STRETCH;
                place.centred(
                    out,
                    icon,
                    (left + ICON_X, y),
                    (w as f32 * share, tall as f32 * share),
                    tint,
                );
            }
            if let Some(ammo) = entry.ammo {
                gauge(&place, res, out, (left + GAUGE_X, y), h * 0.6, ammo);
            }
            if entry.weapon == list.selected {
                chosen = Some((column, row));
            }
        }
    }

    if let Some(column) = list
        .pressed
        .and_then(|n| usize::from(n).checked_sub(1))
        .filter(|&c| c < WEAPON_COLUMNS)
    {
        place.frame(
            out,
            (
                HudImage::WeaponNumberCornerGlow,
                HudImage::WeaponNumberTileGlow,
            ),
            left_of(column),
            WIDTH,
            strip_y,
            strip,
            cap,
            USABLE,
        );
    }
    if let Some((column, row)) = chosen {
        glow(&place, out, left_of(column), WIDTH, row_y(row), (cap, h));
    }
}

/// The chosen weapon's glow: twice the frame's height, its ends centred on the frame's own edges.
fn glow(
    place: &Place<'_>,
    out: &mut HudFrame,
    left: f32,
    width: f32,
    y: f32,
    (cap, h): (f32, f32),
) {
    let corner = HudImage::WeaponBarCornerGlow;
    place.centred(
        out,
        HudImage::WeaponBarTileGlow,
        (left + width / 2.0, y),
        (width - 2.0 * cap, 2.0 * h),
        USABLE,
    );
    place.centred(out, corner, (left, y), (2.0 * cap, 2.0 * h), USABLE);
    place.centred(
        out,
        corner,
        (left + width, y),
        (-2.0 * cap, 2.0 * h),
        USABLE,
    );
}

/// The vertical list: one frame per weapon, centred on the list's position, the first (strongest) weapon at the
/// bottom.
fn draw_vertical(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    rows: &[Option<ListedWeapon>; VERTICAL_ROWS],
    selected: u8,
) {
    let Some((cap_w, cap_h)) = (res.image_size)(HudImage::WeaponBarCorner) else {
        return;
    };
    let weapons: Vec<&ListedWeapon> = rows.iter().flatten().collect();
    if weapons.is_empty() {
        return;
    }
    let (cap, h) = (cap_w as f32, cap_h as f32 * VERTICAL_STRETCH);
    let m = &m.anchored(VERTICAL_POSITION);
    let place = Place::at_canvas_point(m, VERTICAL_POSITION);
    let (centre_x, centre_y) = VERTICAL_POSITION;
    let left = centre_x - VERTICAL_WIDTH / 2.0;
    let half = (weapons.len() as f32 - 1.0) * h / 2.0;
    let row_y = |row: usize| centre_y + half - row as f32 * h;
    let mut chosen = None;
    for (row, entry) in weapons.iter().enumerate() {
        let tint = if entry.usable { USABLE } else { UNUSABLE };
        let y = row_y(row);
        place.frame(
            out,
            (HudImage::WeaponBarCorner, HudImage::WeaponBarTile),
            left,
            VERTICAL_WIDTH,
            y,
            h,
            cap,
            tint,
        );
        let icon = HudImage::WeaponIcon(entry.weapon);
        if let Some((w, tall)) = (res.image_size)(icon) {
            let share = if w >= 255 { 0.2 } else { 0.4 } * VERTICAL_STRETCH;
            place.centred(
                out,
                icon,
                (centre_x + VERTICAL_ICON_X, y),
                (w as f32 * share, tall as f32 * share),
                tint,
            );
        }
        if let (Some(ammo), Some((_, back_h))) =
            (entry.ammo, (res.image_size)(HudImage::WeaponQuantityBack))
        {
            let gauge_h = back_h as f32 * VERTICAL_STRETCH * 1.25;
            gauge(
                &place,
                res,
                out,
                (centre_x + VERTICAL_GAUGE_X, y),
                gauge_h,
                ammo,
            );
        }
        if entry.weapon == selected {
            chosen = Some(row);
        }
    }
    if let Some(row) = chosen {
        glow(&place, out, left, VERTICAL_WIDTH, row_y(row), (cap, h));
    }
}

/// The ammunition gauge centred at `at`: a back, then the fill growing from the bottom, or the empty sign.
fn gauge(
    place: &Place<'_>,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    at: (f32, f32),
    h: f32,
    ammo: f32,
) {
    let Some((w, _)) = (res.image_size)(HudImage::WeaponQuantityBack) else {
        return;
    };
    let w = w as f32;
    place.centred(out, HudImage::WeaponQuantityBack, at, (w, h), USABLE);
    if ammo <= 0.0 {
        place.centred(out, HudImage::WeaponNoAmmo, at, (w * 0.5, h * 0.8), USABLE);
    } else {
        let ammo = ammo.min(1.0);
        place.centred(
            out,
            HudImage::WeaponQuantityFill,
            (at.0, at.1 + (1.0 - ammo) * h * 0.4),
            (w, ammo * h * 0.8),
            USABLE,
        );
    }
}

/// A column's key number with its top left corner at `at`.
fn number(place: &Place<'_>, res: &HudResources<'_>, out: &mut HudFrame, n: usize, at: (f32, f32)) {
    let mut buf = [0u8; COUNT_BUF];
    let text = format_count(n as i64, &mut buf);
    let pos = Vec2 {
        x: place.x(at.0),
        y: place.y(at.1),
    };
    match res.numbers {
        Some(font) if font.line_height() > 0 => {
            let px = place.m.len(NUMBER_HEIGHT) / font.line_height() as f32;
            font.draw_line(out, text, pos, px, HAlign::Left, NUMBER_COLOR);
        }
        _ => out.cmds.push(HudCmd::Text {
            pos,
            text: Cow::Owned(text.to_owned()),
            px: place.m.len(NUMBER_HEIGHT),
            color: NUMBER_COLOR,
            align: HAlign::Left,
        }),
    }
}
