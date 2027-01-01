//! The pictures of the touch controls (T03-094): one SVG for each button and for the two parts of the stick
//! (`assets/touch/*.svg`, our own drawings), turned into textures of exactly the pixels they cover on this screen.
//!
//! Each file holds both looks of its control: the group of class `idle` is what a browser shows, the group of class
//! `pressed` is hidden until [`PRESSED_STYLE`] swaps the two. The view box is [`ART_REACH`] times as wide as the circle the
//! finger hits, which leaves room for the shadow and for the glow of a pressed button.
//!
//! Drawing an SVG is far too slow for every frame, so [`ArtCache`] keeps the textures and draws again only when a
//! control's size in pixels changes (another window, another size setting). A picture that cannot be made is logged once and
//! the control stays the plain disc of [`crate::touch_overlay`].

use std::collections::BTreeMap;

use resvg::{tiny_skia, usvg};
use ss2_platform::touch_controls::{Shape, ShapeKind, TouchButton};
use ss2_render::{ImageHandle, ImageRgba8, Renderer};
use ss2_ui::hud::HudImage;

/// Half the width of a picture, in radii of the control: the drawings have radius 96 in a view box of 256.
pub(crate) const ART_REACH: f32 = 128.0 / 96.0;
/// The largest picture, in pixels a side: far more than a control of the largest size covers on a 4K screen.
const MAX_PIXELS: u32 = 2048;
/// Shows the `pressed` group of a drawing in place of the `idle` one.
const PRESSED_STYLE: &str = ".idle{display:none}.pressed{display:inline}";

/// The drawings, at the number [`drawing_of`] gives.
const DRAWINGS: [&str; 19] = [
    include_str!("../assets/touch/fire.svg"),
    include_str!("../assets/touch/alt_fire.svg"),
    include_str!("../assets/touch/jump.svg"),
    include_str!("../assets/touch/crouch.svg"),
    include_str!("../assets/touch/use.svg"),
    include_str!("../assets/touch/grenade.svg"),
    include_str!("../assets/touch/sprint.svg"),
    include_str!("../assets/touch/previous_weapon.svg"),
    include_str!("../assets/touch/next_weapon.svg"),
    include_str!("../assets/touch/netricsa.svg"),
    include_str!("../assets/touch/pause.svg"),
    include_str!("../assets/touch/mark.svg"),
    include_str!("../assets/touch/stick_base.svg"),
    include_str!("../assets/touch/stick_thumb.svg"),
    include_str!("../assets/touch/chat.svg"),
    include_str!("../assets/touch/combo.svg"),
    include_str!("../assets/touch/left_hand.svg"),
    include_str!("../assets/touch/scope.svg"),
    include_str!("../assets/touch/scores.svg"),
];

/// The drawing of a control in [`DRAWINGS`], and whether it is held.
fn drawing_of(kind: ShapeKind) -> (u8, bool) {
    match kind {
        ShapeKind::Button { button, held } => {
            let drawing = match button {
                TouchButton::Fire => 0,
                TouchButton::AltFire => 1,
                TouchButton::Jump => 2,
                TouchButton::Crouch => 3,
                TouchButton::Use => 4,
                TouchButton::Grenade => 5,
                TouchButton::Sprint => 6,
                TouchButton::PreviousWeapon => 7,
                TouchButton::NextWeapon => 8,
                TouchButton::Netricsa => 9,
                TouchButton::Pause => 10,
                TouchButton::Mark => 11,
                TouchButton::Chat => 14,
                TouchButton::Combo => 15,
                TouchButton::LeftHand => 16,
                TouchButton::Scores => 18,
            };
            (drawing, held)
        }
        ShapeKind::Scope { held } => (17, held),
        ShapeKind::StickBase { held } => (12, held),
        ShapeKind::StickThumb { held } => (13, held),
    }
}

/// The number of one look of a drawing: the `n` of [`HudImage::Touch`].
fn number(drawing: u8, held: bool) -> u8 {
    drawing * 2 + u8::from(held)
}

/// The picture of a control as it is now.
pub(crate) fn image_of(kind: ShapeKind) -> HudImage {
    let (drawing, held) = drawing_of(kind);
    HudImage::Touch(number(drawing, held))
}

/// The pixels a side of the picture of a control of `radius` pixels.
pub(crate) fn pixels(radius: f32) -> u32 {
    ((2.0 * ART_REACH * radius).round() as u32).clamp(1, MAX_PIXELS)
}

/// Draw one look of a drawing `size` pixels a side, with straight alpha as the renderer takes it.
fn draw(svg: &str, held: bool, size: u32) -> Result<ImageRgba8, String> {
    draw_styled(svg, held.then_some(PRESSED_STYLE), size)
}

/// Draw `svg` `size` pixels a side with the rules of `style` over its own, with straight alpha.
pub(crate) fn draw_styled(svg: &str, style: Option<&str>, size: u32) -> Result<ImageRgba8, String> {
    let options = usvg::Options {
        style_sheet: style.map(str::to_owned),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(svg, &options).map_err(|e| e.to_string())?;
    let mut canvas =
        tiny_skia::Pixmap::new(size, size).ok_or_else(|| format!("no canvas of {size} pixels"))?;
    let scale = tiny_skia::Transform::from_scale(
        size as f32 / tree.size().width(),
        size as f32 / tree.size().height(),
    );
    resvg::render(&tree, scale, &mut canvas.as_mut());
    let mut pixels = Vec::with_capacity(size as usize * size as usize * 4);
    for pixel in canvas.pixels() {
        let c = pixel.demultiply();
        pixels.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    let mut image = ImageRgba8 {
        width: size,
        height: size,
        pixels,
    };
    bleed(&mut image);
    Ok(image)
}

/// Give every clear pixel beside a visible one that one's colour. A clear pixel is black otherwise, and a picture that
/// does not lie exactly on the screen's pixels would mix that black into its edge as a dark fringe.
fn bleed(image: &mut ImageRgba8) {
    let (w, h) = (image.width as usize, image.height as usize);
    let visible = image.pixels.clone();
    for y in 0..h {
        for x in 0..w {
            let at = (y * w + x) * 4;
            if visible[at + 3] != 0 {
                continue;
            }
            // The most opaque neighbour's colour.
            let mut best = (0, at);
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let from = (ny * w + nx) * 4;
                    best = best.max((visible[from + 3], from));
                }
            }
            if best.0 > 0 {
                image.pixels[at..at + 3].copy_from_slice(&visible[best.1..best.1 + 3]);
            }
        }
    }
}

/// One look of a drawing that has to be drawn: its number and its size.
type Job = (u8, u32);

/// Draw every job, on a few threads: all the controls at once take a noticeable moment on a phone.
fn draw_all(jobs: &[Job]) -> Vec<(Job, Result<ImageRgba8, String>)> {
    let draw_job = |&(number, size): &Job| {
        let drawing = DRAWINGS
            .get(usize::from(number / 2))
            .ok_or_else(|| format!("no drawing {}", number / 2));
        let image = drawing.and_then(|svg| draw(svg, number % 2 == 1, size));
        ((number, size), image)
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|first| {
                let mine = jobs.iter().skip(first).step_by(threads);
                scope.spawn(move || mine.map(draw_job).collect::<Vec<_>>())
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap_or_default())
            .collect()
    })
}

/// The textures made so far, by number: the size each was asked at, and its handle (`None`: it could not be made).
#[derive(Debug)]
struct ArtCache<H> {
    made: BTreeMap<u8, (u32, Option<H>)>,
}

impl<H: Copy> ArtCache<H> {
    /// Both looks of every control of `shapes` whose picture is not there at the size it has now. Both, so that the first
    /// press of a button does not wait for its drawing.
    fn missing(&self, shapes: &[Shape]) -> Vec<Job> {
        let mut jobs = Vec::new();
        for shape in shapes {
            let size = pixels(shape.radius);
            let (drawing, _) = drawing_of(shape.kind);
            for held in [false, true] {
                let number = number(drawing, held);
                if self.made.get(&number).is_none_or(|(at, _)| *at != size) {
                    jobs.push((number, size));
                }
            }
        }
        jobs
    }

    /// Remember what became of a job; the handle it replaces, to be freed.
    fn put(&mut self, (number, size): Job, handle: Option<H>) -> Option<H> {
        self.made
            .insert(number, (size, handle))
            .and_then(|(_, old)| old)
    }

    fn handle(&self, number: u8) -> Option<H> {
        self.made.get(&number).and_then(|(_, handle)| *handle)
    }
}

/// The touch controls' textures.
#[derive(Debug)]
pub(crate) struct TouchArt {
    cache: ArtCache<ImageHandle>,
}

impl Default for TouchArt {
    fn default() -> Self {
        Self {
            cache: ArtCache {
                made: BTreeMap::new(),
            },
        }
    }
}

impl TouchArt {
    /// Make the pictures `shapes` need and do not have at their size; nothing happens while no size changes.
    pub(crate) fn prepare(&mut self, renderer: &mut Renderer, shapes: &[Shape]) {
        let jobs = self.cache.missing(shapes);
        if jobs.is_empty() {
            return;
        }
        let begun = std::time::Instant::now();
        for (job, image) in draw_all(&jobs) {
            let handle =
                image.and_then(|image| renderer.create_image(&image).map_err(|e| e.to_string()));
            if let Err(e) = &handle {
                tracing::warn!("touch control picture {} not made: {e}", job.0);
            }
            if let Some(old) = self.cache.put(job, handle.ok()) {
                renderer.destroy_image(old);
            }
        }
        tracing::info!(
            pictures = jobs.len(),
            ms = begun.elapsed().as_millis() as u64,
            "touch controls drawn"
        );
    }

    /// The texture of `image`, if it is a touch control's and could be made.
    pub(crate) fn handle(&self, image: HudImage) -> Option<ImageHandle> {
        match image {
            HudImage::Touch(number) => self.cache.handle(number),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_platform::touch_controls::{SecondFire, TouchControls, TouchSettings};

    fn shapes(settings: TouchSettings, width: u32, height: u32) -> Vec<Shape> {
        let mut controls = TouchControls::new(settings, width, height);
        controls.set_team(true);
        controls.set_scores(true);
        controls.set_combo(Some(true));
        let mut shapes = controls.overlay();
        controls.set_second_fire(Some(SecondFire::Scope));
        shapes.extend(
            (controls.overlay().into_iter()).filter(|s| matches!(s.kind, ShapeKind::Scope { .. })),
        );
        shapes
    }

    fn cache() -> ArtCache<u32> {
        ArtCache {
            made: BTreeMap::new(),
        }
    }

    #[test]
    fn every_drawing_is_a_square_that_can_be_drawn_and_looks_different_when_pressed() {
        for (i, svg) in DRAWINGS.iter().enumerate() {
            let tree = usvg::Tree::from_str(svg, &usvg::Options::default())
                .unwrap_or_else(|e| panic!("drawing {i}: {e}"));
            assert_eq!(tree.size().width(), 256.0, "drawing {i}");
            assert_eq!(tree.size().height(), 256.0, "drawing {i}");
            let idle = draw(svg, false, 48).unwrap();
            let pressed = draw(svg, true, 48).unwrap();
            assert_eq!(idle.pixels.len(), 48 * 48 * 4);
            // The middle is drawn on, the corners are clear.
            assert!(idle.pixels[(24 * 48 + 24) * 4 + 3] > 100, "drawing {i}");
            assert_eq!(idle.pixels[3], 0, "drawing {i}");
            let changed = idle
                .pixels
                .chunks(4)
                .zip(pressed.pixels.chunks(4))
                .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 24))
                .count();
            assert!(changed > 48 * 48 / 4, "drawing {i}: {changed} pixels");
        }
    }

    #[test]
    fn every_control_has_its_own_drawing() {
        let mut seen: Vec<u8> = shapes(TouchSettings::default(), 2400, 1080)
            .iter()
            .map(|s| drawing_of(s.kind).0)
            .collect();
        seen.sort_unstable();
        assert_eq!(seen, (0..DRAWINGS.len() as u8).collect::<Vec<_>>());
    }

    #[test]
    fn the_pictures_are_drawn_again_only_when_their_size_changes() {
        let mut cache = cache();
        let normal = shapes(TouchSettings::default(), 2400, 1080);
        let jobs = cache.missing(&normal);
        assert_eq!(jobs.len(), DRAWINGS.len() * 2);
        for (i, job) in (0..).zip(&jobs) {
            // The first one cannot be made: it is not tried again every frame.
            assert_eq!(cache.put(*job, (i > 0).then_some(i)), None);
        }
        assert!(cache.missing(&normal).is_empty());
        assert_eq!(cache.handle(jobs[0].0), None);
        assert_eq!(cache.handle(jobs[1].0), Some(1));
        // Another opacity or hand is no other size.
        let other = TouchSettings {
            opacity: 0.9,
            left_handed: true,
            ..TouchSettings::default()
        };
        assert!(cache.missing(&shapes(other, 2400, 1080)).is_empty());
        let bigger = TouchSettings {
            scale: 1.4,
            ..TouchSettings::default()
        };
        let again = cache.missing(&shapes(bigger, 2400, 1080));
        assert_eq!(again.len(), jobs.len());
        assert_eq!(
            cache.put(again[1], Some(99)),
            Some(1),
            "the old one is freed"
        );
    }

    #[test]
    fn a_clear_pixel_beside_a_coloured_one_has_its_colour() {
        let mut image = ImageRgba8 {
            width: 3,
            height: 1,
            pixels: vec![200, 100, 50, 255, 0, 0, 0, 0, 0, 0, 0, 0],
        };
        bleed(&mut image);
        assert_eq!(
            image.pixels,
            [200, 100, 50, 255, 200, 100, 50, 0, 0, 0, 0, 0]
        );
    }
}
