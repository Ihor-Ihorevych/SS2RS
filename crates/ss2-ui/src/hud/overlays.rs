//! The HUD's on-screen messages that are not part of [`Hud::draw`](super::Hud::draw)'s state (T10-048): the boss's element, the
//! use key's prompt, the respawn line, the campaign's "THE END", a way point's distance and the power-ups. All are
//! drawn in the game's two bitmap fonts, or in the fallback text where a font did not load.
//!
//! **From the original** (`docs/re/hud-classes-params.md`): the positions of the boss element, the power-up stack
//! and the action message, the counters' font at 0.2 and the action message's font (`SeriousVerdana_HD`) at 0.15;
//! the respawn line is centred on the screen over a half-transparent black box. **Chosen:** the scales of the
//! respawn line, "THE END" and the way point's distance, the boss bar's fill colour, the shadow's offset.

use std::borrow::Cow;

use crate::draw::Color;
use crate::geometry::{Rect, Vec2};

use super::{
    BAR_HEIGHT, BarCfg, COUNT_BUF, HudCmd, HudFrame, HudImage, HudMetrics, HudResources,
    NUMBER_SCALE, SimpleStack, WHITE, argb, draw_bar, format_count,
};
use super::{BitmapFont, HAlign, HUD_H, HUD_W};

/// `oahep_fiActionMessage`: its place on the canvas and its scale.
const PROMPT_AT: (f32, f32) = (50.0, 110.0);
const PROMPT_SCALE: f32 = 0.15;
/// The respawn line's scale.
const RESPAWN_SCALE: f32 = 0.175;
/// The box behind the respawn line (0x80000000).
const RESPAWN_BOX: Color = Color([0.0, 0.0, 0.0, 0.5]);
/// "THE END": its scale, height on the canvas and colour.
const END_SCALE: f32 = 0.5;
const END_Y: f32 = 192.0;
const END_COLOR: Color = Color([0.95, 0.8, 0.3, 1.0]);
/// The way point distance's scale.
const DISTANCE_SCALE: f32 = 0.15;
/// The size of a line in the fallback font, canvas units.
const FALLBACK_PX: f32 = 14.0;

/// `SBossSimpleHudElementParams`: position, name offset, bar offset, bar length and holder tile.
pub(crate) const BOSS_POS: (f32, f32) = (210.0, 45.0);
const BOSS_TEXT: (f32, f32) = (40.0, 10.0);
/// The boss's picture: offset from the position and its stretch.
const BOSS_ICON: (f32, f32, f32) = (4.723, 6.92, 0.19);
const BOSS_BAR: BarCfg = BarCfg {
    rel: (30.0, 20.0),
    length: 200.0,
    lead: 20.0,
    holder: argb(0xFFDF_DFDF),
    phase1: argb(0xAFF3_FF1C),
    phase2: argb(0xFF00_82FF),
    flip: false,
};
/// The fill of an invulnerable boss's bar: it switches between these two, `BOSS_FLASH_PERIOD` seconds for both.
const BOSS_FLASH: [u32; 2] = [0xFFDF_DFDF, 0xFF7F_7F7F];
pub(super) const BOSS_FLASH_PERIOD: f32 = 0.5;
/// The bar's maximum in boss healths, and the share of that maximum it shows above the health.
const BOSS_BAR_MAX: f32 = 1.04;
const BOSS_BAR_FLOOR: f32 = 0.04;

/// `PUI_INVISIBILITY`, the one power-up element that is also drawn over a cutscene camera's shot.
const INVISIBILITY: u8 = 6;

/// The seven power-up elements, stacked at one position in the order the original creates them.
const POWER_POS: (f32, f32) = (4.0, 100.0);
const POWER_ICON: (f32, f32, f32) = (-3.0, 5.0, 0.225);
const POWER_TEXT: (f32, f32) = (35.0, 12.0);
/// The stack's order as `PowerUpIndex` numbers: strength, jump, damage, score, speed, invulnerability,
/// invisibility.
const POWER_ORDER: [u8; 7] = [0, 2, 3, 4, 1, 5, 6];

const fn power_bar(holder: u32) -> BarCfg {
    BarCfg {
        rel: (30.0, 20.0),
        length: 70.0,
        lead: 10.0,
        holder: argb(holder),
        phase1: argb(0xEFFF_FFFF),
        phase2: argb(0xFFFF_FFFF),
        flip: false,
    }
}

/// An active power-up as the HUD shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PowerUpShown {
    /// Its `PowerUpIndex`, 0 to 6.
    pub index: u8,
    /// Seconds left.
    pub left: f32,
    /// Seconds it lasts from a pickup (the bar is full there).
    pub duration: f32,
}

/// One line at `at` (window pixels, its top) in `font` at `scale` canvas units per texel, over a shadow.
#[allow(clippy::too_many_arguments)]
fn line(
    m: &HudMetrics,
    out: &mut HudFrame,
    font: Option<&BitmapFont>,
    text: &str,
    at: Vec2,
    scale: f32,
    align: HAlign,
    color: Color,
) {
    let Some(font) = font else {
        out.cmds.push(HudCmd::Text {
            pos: at,
            text: Cow::Owned(text.to_owned()),
            px: m.font_px(FALLBACK_PX, 1, m.text),
            color,
            align,
        });
        return;
    };
    let px = m.font_px(scale, font.line_height(), m.text);
    let drop = m.len(1.0);
    let shadow_at = Vec2 {
        x: at.x + drop,
        y: at.y + drop,
    };
    let shade = Color([0.0, 0.0, 0.0, color.0[3] * 0.75]);
    font.draw_line(out, text, shadow_at, px, align, shade);
    font.draw_line(out, text, at, px, align, color);
}

/// The boss's element at the top of the screen: its health bar and its name over it.
///
/// The boss's own picture (`mpp_ptxBossIcon`; `icon` is its [`HudImage::BossIcon`] number) stands left of the bar; the
/// name `cecil` means "no name" (`CBossSimpleHudElement`).
///
/// `ratio` is the boss's health of its maximum; the bar shows a little more, so a living boss keeps a sliver.
/// `flash` is the seconds of the flash of an invulnerable boss ([`Hud::boss_flash`](super::Hud::boss_flash)), `None`
/// for one that can be hurt.
pub fn boss(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    name: &str,
    ratio: f32,
    icon: Option<u8>,
    flash: Option<f32>,
) {
    let shown = BossShown {
        name,
        ratio,
        icon,
        flash,
    };
    boss_under(m, res, out, &shown, 0.0);
}

/// What [`boss`] shows, for [`Hud::draw_in_with`](super::Hud::draw_in_with), which stacks it (T10-162).
pub struct BossShown<'a> {
    /// The name over the bar.
    pub name: &'a str,
    /// The boss's health of its maximum.
    pub ratio: f32,
    /// Its [`HudImage::BossIcon`] number.
    pub icon: Option<u8>,
    /// The seconds of the flash of an invulnerable boss.
    pub flash: Option<f32>,
}

/// The stacked elements that are not part of the HUD's state.
#[derive(Default)]
pub struct StackExtras<'a> {
    /// The boss fight's bar, if one is on.
    pub boss: Option<BossShown<'a>>,
    /// The active power-ups.
    pub power_ups: &'a [PowerUpShown],
}

/// [`boss`], `dy` canvas units under its place; returns the height it takes in the stack.
pub(crate) fn boss_under(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    shown: &BossShown<'_>,
    dy: f32,
) -> f32 {
    let &BossShown {
        name,
        ratio,
        icon,
        flash,
    } = shown;
    let pos = (BOSS_POS.0, BOSS_POS.1 + dy);
    let mut height = BAR_HEIGHT + 14.0;
    // The bar is centred although it starts in the left third.
    let m = &m.anchored((HUD_W / 2.0, BOSS_POS.1));
    let mut bar = BOSS_BAR;
    if let Some(seconds) = flash {
        let dark = seconds.rem_euclid(BOSS_FLASH_PERIOD) >= BOSS_FLASH_PERIOD / 2.0;
        bar.phase1 = argb(BOSS_FLASH[usize::from(dark)]);
    }
    let fill = (ratio / BOSS_BAR_MAX + BOSS_BAR_FLOOR).clamp(0.0, 1.0);
    draw_bar(m, res, out, pos, &bar, fill, 0.0);
    if let Some(index) = icon {
        let image = HudImage::BossIcon(index);
        if let Some((w, h)) = (res.image_size)(image) {
            let (ix, iy, stretch) = BOSS_ICON;
            let rect = m.rect(
                pos.0 + ix,
                pos.1 + iy,
                w as f32 * stretch,
                h as f32 * stretch,
            );
            out.image(image, rect, WHITE);
            height = height.max(iy + h as f32 * stretch);
        }
    }
    if name.eq_ignore_ascii_case("cecil") {
        return height;
    }
    let at = m.point(pos.0 + BOSS_TEXT.0, pos.1 + BOSS_TEXT.1);
    line(
        m,
        out,
        res.numbers,
        name,
        at,
        NUMBER_SCALE,
        HAlign::Left,
        WHITE,
    );
    height
}

/// The action message of what the use key would use.
pub fn action_prompt(m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame, text: &str) {
    let m = &m.anchored(PROMPT_AT);
    let at = m.point(PROMPT_AT.0, PROMPT_AT.1);
    line(
        m,
        out,
        res.messages,
        text,
        at,
        PROMPT_SCALE,
        HAlign::Left,
        WHITE,
    );
}

/// The line a dead player reads, in the middle of the screen over a dark box.
pub fn respawn_prompt(m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame, text: &str) {
    // In the middle of the screen: only its size follows the player's.
    let m = &m.anchored((HUD_W / 2.0, HUD_H / 2.0));
    let centre = m.center();
    let (w, h) = match res.messages {
        Some(font) => {
            let px = m.font_px(RESPAWN_SCALE, font.line_height(), m.text);
            (font.width(text) as f32 * px, font.line_height() as f32 * px)
        }
        None => (m.len(200.0) * m.text, m.len(FALLBACK_PX * 1.3) * m.text),
    };
    let pad = m.len(4.0);
    out.quad(
        Rect {
            x: centre.x - w / 2.0 - pad,
            y: centre.y - h / 2.0 - pad,
            w: w + 2.0 * pad,
            h: h + 2.0 * pad,
        },
        RESPAWN_BOX,
    );
    let at = Vec2 {
        x: centre.x,
        y: centre.y - h / 2.0,
    };
    line(
        m,
        out,
        res.messages,
        text,
        at,
        RESPAWN_SCALE,
        HAlign::Center,
        WHITE,
    );
}

/// What a player with no lives left reads (T10-044): "Game over" above the middle of the screen and the
/// way on below it, over one dark box that holds both.
pub fn game_over(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    title: &str,
    hint: &str,
) {
    // In the middle of the screen: only its size follows the player's.
    let m = &m.anchored((HUD_W / 2.0, HUD_H / 2.0));
    let centre = m.center();
    let gap = m.len(3.0);
    let measure = |text: &str| match res.messages {
        Some(font) => {
            let px = m.font_px(RESPAWN_SCALE, font.line_height(), m.text);
            (font.width(text) as f32 * px, font.line_height() as f32 * px)
        }
        None => (m.len(200.0) * m.text, m.len(FALLBACK_PX * 1.3) * m.text),
    };
    let ((title_w, title_h), (hint_w, hint_h)) = (measure(title), measure(hint));
    let w = title_w.max(hint_w);
    let pad = m.len(4.0);
    out.quad(
        Rect {
            x: centre.x - w / 2.0 - pad,
            y: centre.y - gap - title_h - pad,
            w: w + 2.0 * pad,
            h: title_h + hint_h + 2.0 * gap + 2.0 * pad,
        },
        RESPAWN_BOX,
    );
    let above = Vec2 {
        x: centre.x,
        y: centre.y - gap - title_h,
    };
    let below = Vec2 {
        x: centre.x,
        y: centre.y + gap,
    };
    for (text, at) in [(title, above), (hint, below)] {
        line(
            m,
            out,
            res.messages,
            text,
            at,
            RESPAWN_SCALE,
            HAlign::Center,
            WHITE,
        );
    }
}

/// The end of the campaign.
pub fn the_end(m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame, text: &str) {
    // In the middle of the screen: only its size follows the player's.
    let m = &m.anchored((HUD_W / 2.0, HUD_H / 2.0));
    let at = Vec2 {
        x: m.center().x,
        y: m.point(0.0, END_Y).y,
    };
    line(
        m,
        out,
        res.numbers,
        text,
        at,
        END_SCALE,
        HAlign::Center,
        END_COLOR,
    );
}

/// A way point's distance (`%1 m`), its middle at `at` (window pixels).
pub fn distance(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    metres: i64,
    at: Vec2,
    color: Color,
) {
    let height = res.numbers.map_or(m.len(FALLBACK_PX), |font| {
        font.line_height() as f32 * m.len(DISTANCE_SCALE)
    });
    let top = Vec2 {
        x: at.x,
        y: at.y - height / 2.0,
    };
    line(
        m,
        out,
        res.numbers,
        &format!("{metres} m"),
        top,
        DISTANCE_SCALE,
        HAlign::Center,
        color,
    );
}

/// The part of the stack drawn over a cutscene camera's shot: of the seven elements only Invisibility's entry is
/// flagged "render on camera".
pub fn power_ups_on_camera(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    active: &[PowerUpShown],
) {
    if let Some(p) = active.iter().find(|p| p.index == INVISIBILITY) {
        power_ups(m, res, out, std::slice::from_ref(p));
    }
}

/// The active power-ups, one element under the other: icon, bar of the time left and the seconds.
pub fn power_ups(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    active: &[PowerUpShown],
) {
    power_ups_under(m, res, out, active, &mut SimpleStack::default());
}

/// [`power_ups`] on the HUD's running height: the first stands at its place unless a power-up was drawn last.
pub(crate) fn power_ups_under(
    m: &HudMetrics,
    res: &HudResources<'_>,
    out: &mut HudFrame,
    active: &[PowerUpShown],
    stack: &mut SimpleStack,
) {
    let m = &m.anchored(POWER_POS);
    for index in POWER_ORDER {
        let Some(p) = active.iter().find(|p| p.index == index) else {
            continue;
        };
        let y = POWER_POS.1 + stack.under(POWER_POS);
        let image = HudImage::PowerUp(index);
        let mut height = BAR_HEIGHT + 14.0;
        if let Some((w, h)) = (res.image_size)(image) {
            let (ix, iy, stretch) = POWER_ICON;
            out.image(
                image,
                m.rect(
                    POWER_POS.0 + ix,
                    y + iy,
                    w as f32 * stretch,
                    h as f32 * stretch,
                ),
                WHITE,
            );
            height = height.max(iy + h as f32 * stretch);
        }
        // The two score and speed holders are a shade darker.
        let holder = if matches!(index, 1 | 4) {
            0xFFC2_C2C2
        } else {
            0xFFDF_DFDF
        };
        let fill = if p.duration > 0.0 {
            (p.left / p.duration).clamp(0.0, 1.0)
        } else {
            0.0
        };
        draw_bar(m, res, out, (POWER_POS.0, y), &power_bar(holder), fill, 0.0);
        let mut buf = [0u8; COUNT_BUF];
        let seconds = format_count(p.left.max(0.0).ceil() as i64, &mut buf);
        let at = m.point(POWER_POS.0 + POWER_TEXT.0, y + POWER_TEXT.1);
        line(
            m,
            out,
            res.numbers,
            seconds,
            at,
            NUMBER_SCALE,
            HAlign::Left,
            WHITE,
        );
        stack.drew(POWER_POS, height);
    }
}
