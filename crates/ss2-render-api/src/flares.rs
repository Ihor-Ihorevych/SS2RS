//! Lens flares and lamp glows (roadmap T04-089): what a level hands the renderer, and the part of the work done on
//! the CPU: where a flare is on the screen and how far it has faded. The behaviour is the original engine's flare
//! renderable.
//!
//! A flare is drawn when its source is on the screen and not hidden: a square of the source's radius (at least 4
//! pixels wide) facing the camera is tested against the world's depth, and the visible fraction of it fades the
//! flare. Each part is an additive quad on the line from the source (offset 1) through the screen's centre (offset 0),
//! its half-width the part's size times the screen's width and never less than the source's radius.
//!
//! A flare standing in the sky's own little scene (next to the sky entity, the suns) is **background**: it is seen
//! from the sky's viewer, so it moves with the camera, and any level geometry hides it.

use ss2_core::math::{Vec2, Vec3};

use crate::Camera;

/// [`FlarePart::flags`]: the part's size shrinks as it fades.
pub const FADE_SIZE: u32 = 1;
/// [`FlarePart::flags`]: the part dims as it fades.
pub const FADE_INTENSITY: u32 = 2;
/// [`FlarePart::flags`]: the part also fades as the source leaves the screen's centre.
pub const FADE_OFF_CENTRE: u32 = 4;

/// The screen glare shows while the source is nearer the screen's centre than this, in half screen widths.
const GLARE_RADIUS: f32 = 0.2;
/// The smallest width in pixels of the square that is tested for occlusion.
const MIN_PROBE: f32 = 4.0;

/// One textured quad of a flare.
#[derive(Clone, Debug, PartialEq)]
pub struct FlarePart<T> {
    /// The image.
    pub texture: T,
    /// Multiplicative tint, ARGB.
    pub color: u32,
    /// Where on the line source (1) to screen centre (0); negative is beyond the centre.
    pub offset: f32,
    /// Half-width as a fraction of the screen's width.
    pub size: f32,
    /// Width over height.
    pub aspect: f32,
    /// Multiplier of the brightness of the flare's colour.
    pub amplification: f32,
    /// How much of the saturation of the flare's colour is taken away (0 to 1).
    pub desaturation: f32,
    /// Multiplier of the flare's fade distances.
    pub falloff: f32,
    /// Degrees the quad turns when the source is at the screen's left or right edge.
    pub rotation: f32,
    /// [`FADE_SIZE`], [`FADE_INTENSITY`], [`FADE_OFF_CENTRE`].
    pub flags: u32,
}

/// One flare of a level.
#[derive(Clone, Debug, PartialEq)]
pub struct Flare<T> {
    /// The source in the world; for a background flare, its offset from the sky's viewer.
    pub position: Vec3,
    /// Seen as part of the sky (see the module's text).
    pub background: bool,
    /// The flare's colour, ARGB.
    pub color: u32,
    /// Distance up to which the flare is at full strength (before a part's falloff).
    pub near: f32,
    /// Distance from which it is gone (before a part's falloff).
    pub far: f32,
    /// Half-size of the source: what is tested for occlusion.
    pub radius: f32,
    /// Strength of the screen glare when looking straight at it (0 to 1).
    pub glare: f32,
    /// The quads, in drawing order.
    pub parts: Vec<FlarePart<T>>,
}

impl<T> Flare<T> {
    /// The same flare with every part's texture mapped.
    pub fn map<U>(&self, mut f: impl FnMut(&T) -> U) -> Flare<U> {
        Flare {
            position: self.position,
            background: self.background,
            color: self.color,
            near: self.near,
            far: self.far,
            radius: self.radius,
            glare: self.glare,
            parts: self
                .parts
                .iter()
                .map(|p| FlarePart {
                    texture: f(&p.texture),
                    color: p.color,
                    offset: p.offset,
                    size: p.size,
                    aspect: p.aspect,
                    amplification: p.amplification,
                    desaturation: p.desaturation,
                    falloff: p.falloff,
                    rotation: p.rotation,
                    flags: p.flags,
                })
                .collect(),
        }
    }
}

/// A flare as one camera sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlareView {
    /// The source in normalised device coordinates (x right, y up, ±1 at the edges).
    pub ndc: Vec2,
    /// The reverse-Z depth the source is tested at: it is visible where the world's depth is no greater.
    pub depth: f32,
    /// Half-width in pixels of the square tested for occlusion.
    pub probe: f32,
    /// Distance from the camera to the source's box.
    pub distance: f32,
    /// Distance of the source from the screen's centre, in half screen widths.
    pub off_centre: f32,
}

impl FlareView {
    /// `flare` as `camera` sees it on a `width` by `height` screen; `None` behind the camera.
    pub fn new<T>(flare: &Flare<T>, camera: &Camera, width: f32, height: f32) -> Option<Self> {
        let aspect = width / height.max(1.0);
        let offset = if flare.background {
            flare.position
        } else {
            flare.position - camera.position
        };
        let vp = camera.view_projection(aspect);
        let at = camera.position + offset;
        let clip = vp * at.extend(1.0);
        if clip.w <= 0.01 {
            return None;
        }
        let ndc = Vec2::new(clip.x, clip.y) / clip.w;
        let side = vp * (at + camera.right() * flare.radius).extend(1.0);
        let radius_px = (side.x / side.w - ndc.x).abs() * 0.5 * width;
        Some(Self {
            ndc,
            depth: if flare.background {
                0.0
            } else {
                clip.z / clip.w
            },
            probe: radius_px.max(MIN_PROBE * 0.5),
            distance: (offset.abs() - Vec3::splat(flare.radius))
                .max(Vec3::ZERO)
                .length(),
            off_centre: Vec2::new(ndc.x, ndc.y / aspect).length(),
        })
    }

    /// How strong `part` of `flare` is from its distance and place on the screen, before occlusion (0 to 1).
    pub fn fade<T>(&self, flare: &Flare<T>, part: &FlarePart<T>) -> f32 {
        let (near, far) = (flare.near * part.falloff, flare.far * part.falloff);
        let mut f = if self.distance <= near {
            1.0
        } else if self.distance < far {
            (far - self.distance) / (far - near)
        } else {
            0.0
        };
        if part.flags & FADE_OFF_CENTRE != 0 {
            f *= (1.0 - self.off_centre * 0.5).clamp(0.0, 1.0);
        }
        f
    }

    /// The angle in radians `part` is turned by, counter-clockwise.
    pub fn angle<T>(&self, part: &FlarePart<T>) -> f32 {
        (self.ndc.x * part.rotation).to_radians()
    }

    /// The opacity of the screen glare of `flare`, before occlusion.
    pub fn glare<T>(&self, flare: &Flare<T>) -> f32 {
        if self.off_centre >= GLARE_RADIUS {
            return 0.0;
        }
        (1.0 - self.off_centre / GLARE_RADIUS) * flare.glare.clamp(0.0, 1.0)
    }
}

/// The red, green and blue (0 to 1, as stored, not linear) of an ARGB colour.
pub fn rgb(argb: u32) -> [f32; 3] {
    let channel = |shift: u32| ((argb >> shift) & 0xff) as f32 / 255.0;
    [channel(16), channel(8), channel(0)]
}

/// The colour a part is drawn with at full strength: the flare's colour, its brightness amplified and its saturation
/// reduced as the part says, times the part's tint.
pub fn part_color<T>(flare_color: u32, part: &FlarePart<T>) -> [f32; 3] {
    let base = rgb(flare_color);
    let max = base.iter().copied().fold(0.0f32, f32::max);
    let min = base.iter().copied().fold(1.0f32, f32::min);
    let value = (max * part.amplification).clamp(0.0, 1.0);
    let keep = (1.0 - part.desaturation).clamp(0.0, 1.0);
    let tint = rgb(part.color);
    std::array::from_fn(|i| {
        // Hue and saturation as they were: each channel's share of the range below the value.
        let share = if max > min {
            (max - base[i]) / max
        } else {
            0.0
        };
        value * (1.0 - share * keep) * tint[i]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(flags: u32) -> FlarePart<()> {
        FlarePart {
            texture: (),
            color: 0xFFFF_8000,
            offset: 1.0,
            size: 0.1,
            aspect: 1.0,
            amplification: 0.5,
            desaturation: 1.0,
            falloff: 0.5,
            rotation: 90.0,
            flags,
        }
    }

    fn flare(position: Vec3, background: bool) -> Flare<()> {
        Flare {
            position,
            background,
            color: 0xFFFF_FFFF,
            near: 10.0,
            far: 30.0,
            radius: 0.5,
            glare: 0.5,
            parts: vec![part(FADE_INTENSITY)],
        }
    }

    #[test]
    fn a_flare_is_placed_faded_by_distance_and_hidden_behind_the_camera() {
        let camera = Camera::default();
        let f = flare(Vec3::new(0.0, 0.0, -10.5), false);
        let v = FlareView::new(&f, &camera, 800.0, 600.0).unwrap();
        assert!(v.ndc.length() < 1e-5 && v.depth > 0.0);
        assert!((v.distance - 10.0).abs() < 1e-4);
        // Near 5 and far 15 with the part's falloff: half way.
        assert!((v.fade(&f, &f.parts[0]) - 0.5).abs() < 1e-4);
        assert!((v.glare(&f) - 0.5).abs() < 1e-4);
        // Never smaller than four pixels across.
        let far = flare(Vec3::new(0.0, 0.0, -10_000.0), false);
        let v = FlareView::new(&far, &camera, 800.0, 600.0).unwrap();
        assert!((v.probe - 2.0).abs() < 1e-6);
        let behind = flare(Vec3::new(0.0, 0.0, 10.0), false);
        assert!(FlareView::new(&behind, &camera, 800.0, 600.0).is_none());
    }

    #[test]
    fn a_background_flare_moves_with_the_camera_and_sits_at_the_far_depth() {
        let mut camera = Camera::default();
        let f = flare(Vec3::new(0.0, 0.0, -10.0), true);
        let here = FlareView::new(&f, &camera, 800.0, 600.0).unwrap();
        camera.position = Vec3::new(500.0, -20.0, 7.0);
        let there = FlareView::new(&f, &camera, 800.0, 600.0).unwrap();
        assert!((here.ndc - there.ndc).length() < 1e-4);
        assert!((here.distance - there.distance).abs() < 1e-4);
        assert!(there.depth.abs() < f32::EPSILON);
    }

    #[test]
    fn a_part_colour_amplifies_and_desaturates_before_tinting() {
        let white = part_color(0xFFFF_FFFF, &part(0));
        assert!((white[0] - 0.5).abs() < 1e-3 && (white[1] - 0.5 * 128.0 / 255.0).abs() < 1e-3);
        assert!(white[2].abs() < 1e-6);
        // A red flare fully desaturated is as white as a white one.
        let red = part_color(0xFFFF_0000, &part(0));
        assert!((red[1] - white[1]).abs() < 1e-3);
        let mut keep = part(0);
        keep.desaturation = 0.0;
        assert!(part_color(0xFFFF_0000, &keep)[1].abs() < 1e-6);
    }
}
