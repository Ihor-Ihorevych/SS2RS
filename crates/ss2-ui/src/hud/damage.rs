//! The damage indicators (T10-003; `CDamageHudElement`, `docs/re/hud-classes-special.md`, and the player puppet's
//! `OnReceiveDamage`): a red flash along the screen edge the hit came from and an arrow pointing at it.
//!
//! **From the original.** The edge is chosen when the hit lands, from the direction **towards the source** in
//! the player's own frame: the axis with the largest component wins (ties go to the next axis in the order
//! x, y, z); on the x axis a source on the left is the **left** edge and on the right the **right** edge; on the
//! z axis a source ahead is the **top** edge and one behind the **bottom** edge; on the y axis a source above is
//! the top edge and below the bottom edge. A hit with no direction, and the damage types drowning, heat and cold,
//! always flash the **bottom** edge. Each edge keeps one flash; a new hit on an edge restarts it. A flash lasts
//! `dhep_fDuration` = 1 second and fades **linearly** to nothing; its colour runs from `0xFF79183C` (a small hit)
//! to `0xFFFF0000` (a hit of the player's whole nominal health or more) by the share of the nominal health the hit
//! took (at least 1 point, at most the nominal health); the arrow is drawn in `0xFF990000`. The flash band is
//! `dhep_fWidth` = 200 canvas units wide and spans the edge's full length (640 units for the top and bottom, 480
//! for the sides).
//!
//! The arrow is its texture's own size (16 by 64 texels, one canvas unit per texel) centred in the middle of the band
//! (100 units in from the edge, half way along it), drawn in the colour above with the flash's own fade (T10-058).

use crate::accessibility::FlashLimiter;
use crate::draw::Color;
use crate::geometry::Rect;

use super::frame::{HudFrame, HudImage};
use super::metrics::{HUD_H, HUD_W, HudMetrics};

/// A side of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Hit from ahead (or above).
    Top,
    /// Hit from behind, below, or with no direction.
    Bottom,
    /// Hit from the left.
    Left,
    /// Hit from the right.
    Right,
}

impl Edge {
    const ALL: [Edge; 4] = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];

    fn index(self) -> usize {
        match self {
            Edge::Top => 0,
            Edge::Bottom => 1,
            Edge::Left => 2,
            Edge::Right => 3,
        }
    }
}

/// Seconds a flash lasts (`dhep_fDuration`).
pub const FLASH_SECONDS: f32 = 1.0;
/// The band's width in canvas units (`dhep_fWidth`).
pub const BAND_WIDTH: f32 = 200.0;
/// The nominal health a hit's share is measured against.
pub const NOMINAL_HEALTH: f32 = 100.0;

const COLOR_MIN: [f32; 3] = [
    0x79 as f32 / 255.0,
    0x18 as f32 / 255.0,
    0x3C as f32 / 255.0,
];
const COLOR_MAX: [f32; 3] = [1.0, 0.0, 0.0];
const COLOR_ARROW: [f32; 3] = [0x99 as f32 / 255.0, 0.0, 0.0];

/// The edge a hit flashes. `towards_source` is the direction from the player to whatever hurt it, in the
/// player's own frame: `x` to the right, `y` up, `z` **ahead**. `None` (or a zero vector) is a hit with no
/// direction.
pub fn edge_for(towards_source: Option<[f32; 3]>) -> Edge {
    let Some([x, y, z]) = towards_source else {
        return Edge::Bottom;
    };
    if !(x.is_finite() && y.is_finite() && z.is_finite()) {
        return Edge::Bottom;
    }
    let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
    if ax == 0.0 && ay == 0.0 && az == 0.0 {
        return Edge::Bottom;
    }
    if ax > ay && ax > az {
        if x <= 0.0 { Edge::Left } else { Edge::Right }
    } else if ay > az {
        if y > 0.0 { Edge::Top } else { Edge::Bottom }
    } else if z > 0.0 {
        Edge::Top
    } else {
        Edge::Bottom
    }
}

/// The flash colour of a hit of `amount` points, as red, green, blue (0 to 1).
pub fn flash_rgb(amount: f32) -> [f32; 3] {
    let amount = if amount.is_finite() { amount } else { 1.0 };
    let t = (amount.clamp(1.0, NOMINAL_HEALTH) / NOMINAL_HEALTH).clamp(0.0, 1.0);
    [
        COLOR_MIN[0] + (COLOR_MAX[0] - COLOR_MIN[0]) * t,
        COLOR_MIN[1] + (COLOR_MAX[1] - COLOR_MIN[1]) * t,
        COLOR_MIN[2] + (COLOR_MAX[2] - COLOR_MIN[2]) * t,
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Flash {
    age: f32,
    rgb: [f32; 3],
}

/// The four edges' flashes.
#[derive(Clone, Debug, PartialEq)]
pub struct DamageFlashes {
    flashes: [Option<Flash>; 4],
    /// Multiplier on every flash's opacity (the reduce-flashing option; 1 shows them as authored).
    strength: f32,
    /// Whether flashes are limited to a few a second ([`FlashLimiter`], the same option).
    limit: bool,
    limiter: FlashLimiter,
    /// Seconds advanced, the limiter's clock.
    clock: f32,
}

impl Default for DamageFlashes {
    fn default() -> Self {
        Self {
            flashes: [None; 4],
            strength: 1.0,
            limit: false,
            limiter: FlashLimiter::new(),
            clock: 0.0,
        }
    }
}

impl DamageFlashes {
    /// A hit of `amount` points lands on `edge`: that edge's flash restarts, unless flashes are limited
    /// ([`Self::set_limit`]) and too many have started in the last second.
    pub fn hit(&mut self, edge: Edge, amount: f32) {
        if !self.limiter.allow(self.clock, self.limit) {
            return;
        }
        self.flashes[edge.index()] = Some(Flash {
            age: 0.0,
            rgb: flash_rgb(amount),
        });
    }

    /// Scale every flash's opacity by `strength` (0 to 1; `Accessibility::flash_strength`): 1 is the default look.
    pub fn set_strength(&mut self, strength: f32) {
        self.strength = if strength.is_finite() {
            strength.clamp(0.0, 1.0)
        } else {
            1.0
        };
    }

    /// Let at most three flashes a second start (the reduce-flashing option).
    pub fn set_limit(&mut self, limit: bool) {
        self.limit = limit;
    }

    /// Advance `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        self.clock += dt.max(0.0);
        for slot in &mut self.flashes {
            if let Some(f) = slot {
                f.age += dt.max(0.0);
                if f.age >= FLASH_SECONDS {
                    *slot = None;
                }
            }
        }
    }

    /// The opacity of `edge`'s flash now, 0 to 1 (0 when it has none).
    pub fn opacity(&self, edge: Edge) -> f32 {
        self.flashes[edge.index()].map_or(0.0, |f| {
            (1.0 - f.age / FLASH_SECONDS).clamp(0.0, 1.0) * self.strength
        })
    }

    /// Whether any edge flashes.
    pub fn any(&self) -> bool {
        self.flashes.iter().any(Option::is_some)
    }

    /// Forget every flash (a level change, a respawn).
    pub fn clear(&mut self) {
        self.flashes = [None; 4];
    }

    /// Draw the flashes and their arrows. `arrow_texels` is the size of the arrow picture (`HudImage::ArrowSide`) in
    /// texels; `None` draws no arrow.
    pub fn draw(&self, m: &HudMetrics, out: &mut HudFrame, arrow_texels: Option<(f32, f32)>) {
        for edge in Edge::ALL {
            let Some(f) = self.flashes[edge.index()] else {
                continue;
            };
            let a = self.opacity(edge);
            let band = Color([f.rgb[0], f.rgb[1], f.rgb[2], a]);
            let (image, rect, uv) = match edge {
                Edge::Top => (
                    HudImage::DamageFlat,
                    m.rect(0.0, 0.0, HUD_W, BAND_WIDTH),
                    [0.0, 0.0, 1.0, 1.0],
                ),
                Edge::Bottom => (
                    HudImage::DamageFlat,
                    m.rect(0.0, HUD_H - BAND_WIDTH, HUD_W, BAND_WIDTH),
                    [0.0, 1.0, 1.0, 0.0],
                ),
                Edge::Left => (
                    HudImage::DamageSide,
                    m.rect(0.0, 0.0, BAND_WIDTH, HUD_H),
                    [0.0, 0.0, 1.0, 1.0],
                ),
                Edge::Right => (
                    HudImage::DamageSide,
                    m.rect(HUD_W - BAND_WIDTH, 0.0, BAND_WIDTH, HUD_H),
                    [1.0, 0.0, 0.0, 1.0],
                ),
            };
            // The band reaches the window's own edge, not only the HUD area's.
            out.image_uv(image, widen(m, edge, rect), uv, band);
            if let Some((tw, th)) = arrow_texels {
                let arrow = Color([COLOR_ARROW[0], COLOR_ARROW[1], COLOR_ARROW[2], a]);
                // The side picture is `tw` by `th` texels and points left; the flat one is its transpose and
                // points up. The right and bottom edges mirror them.
                let (mid_x, mid_y) = (HUD_W / 2.0, HUD_H / 2.0);
                let (image, rect, uv) = match edge {
                    Edge::Left => (
                        HudImage::ArrowSide,
                        m.rect(BAND_WIDTH / 2.0 - tw / 2.0, mid_y - th / 2.0, tw, th),
                        [0.0, 0.0, 1.0, 1.0],
                    ),
                    Edge::Right => (
                        HudImage::ArrowSide,
                        m.rect(
                            HUD_W - BAND_WIDTH / 2.0 - tw / 2.0,
                            mid_y - th / 2.0,
                            tw,
                            th,
                        ),
                        [1.0, 0.0, 0.0, 1.0],
                    ),
                    Edge::Top => (
                        HudImage::ArrowFlat,
                        m.rect(mid_x - th / 2.0, BAND_WIDTH / 2.0 - tw / 2.0, th, tw),
                        [0.0, 0.0, 1.0, 1.0],
                    ),
                    Edge::Bottom => (
                        HudImage::ArrowFlat,
                        m.rect(
                            mid_x - th / 2.0,
                            HUD_H - BAND_WIDTH / 2.0 - tw / 2.0,
                            th,
                            tw,
                        ),
                        [0.0, 1.0, 1.0, 0.0],
                    ),
                };
                out.image_uv(image, rect, uv, arrow);
            }
        }
    }
}

/// The most frost sprites on the screen (`fhep_ctMaxCount` of `CFreezingHudElementParams`).
const FROST_COUNT: u32 = 300;
/// A frost sprite's side in canvas units, before and after its depth makes it larger (`fhep_fMinSize`, `fhep_fMaxSize`).
const FROST_SIZE: (f32, f32) = (80.0, 150.0);
/// How far from the canvas' middle the outermost frost stands: its corners' distance.
const FROST_REACH: f32 = 400.0;
/// The keys of `fhep_gradColorOverLife`: white, clear up to the first depth and opaque from the second.
const FROST_FADE: (f32, f32) = (0.19, 0.99);

/// The fixed number `lane` of frost sprite `index`, in 0 to 1. **Stand-in**: the original takes these from a random
/// table of its own, so its sprites stand at other places; this sequence is ours.
fn frost_random(index: u32, lane: u32) -> f32 {
    let mut x = (index * 3 + lane + 1).wrapping_mul(0x9E37_79B9);
    x = (x ^ (x >> 16)).wrapping_mul(0x85EB_CA6B);
    x = (x ^ (x >> 13)).wrapping_mul(0xC2B2_AE35);
    // The upper 24 bits, which an `f32` holds exactly.
    ((x ^ (x >> 16)) >> 8) as f32 / (1u32 << 24) as f32
}

/// T10-161: the freezing element (`CFreezingHudElement`, `hud-classes-special.md` section 4). Every sprite of the frost
/// keeps its own angle and distance from the middle; it appears when the player's freezing ratio reaches its threshold,
/// the outer ones first, and grows and whitens with the ratio beyond it. 0 draws nothing.
pub fn draw_frost(m: &HudMetrics, out: &mut HudFrame, ratio: f32) {
    let ratio = ratio.clamp(0.0, 1.0);
    if ratio <= 0.0 {
        return;
    }
    for index in 0..FROST_COUNT {
        let threshold = frost_random(index, 1).powi(2);
        let depth = ratio - threshold;
        let alpha = ((depth - FROST_FADE.0) / (FROST_FADE.1 - FROST_FADE.0)).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            continue;
        }
        let (sin, cos) = (frost_random(index, 0) * std::f32::consts::TAU).sin_cos();
        let reach = FROST_REACH * (1.0 - threshold);
        // A screen effect: the places stretch with the whole window, the sprites stay square.
        let x = (HUD_W / 2.0 + cos * reach) / HUD_W * m.window.0;
        let y = (HUD_H / 2.0 + sin * reach) / HUD_H * m.window.1;
        let (min, max) = FROST_SIZE;
        let side = m.len(min + (max - min) * frost_random(index, 2) * depth);
        let rect = Rect {
            x: x - side / 2.0,
            y: y - side / 2.0,
            w: side,
            h: side,
        };
        out.image_uv(
            HudImage::FrostSprite,
            rect,
            [0.0, 0.0, 1.0, 1.0],
            Color([1.0, 1.0, 1.0, alpha]),
        );
    }
}

/// `rect` stretched to the window's own side on the edge it hugs.
fn widen(m: &HudMetrics, edge: Edge, mut rect: Rect) -> Rect {
    match edge {
        Edge::Left => {
            rect.w += rect.x;
            rect.x = 0.0;
        }
        Edge::Right => rect.w = m.window.0 - rect.x,
        Edge::Top | Edge::Bottom => {}
    }
    rect
}
