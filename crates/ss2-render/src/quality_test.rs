//! The short performance test behind the Video page's "Auto detect quality" (T10-143).
//!
//! The original's test (`gfxTestPerformance`) measures how many vertices and how many pixels a second the card draws with several shaders, and picks
//! one of its five levels from the figures. **Stand-in:** ours measures only how fast full-screen blended layers are filled, at the size of the window,
//! and the figures that separate the tiers are our own. It runs only when the button is pressed and is bounded by [`BUDGET_SECONDS`].

use std::time::Instant;

use ss2_render_api::quality::QualityTier;
use ss2_ui::{Color, Rect};

use crate::context::{RenderError, Renderer};
use crate::ui_frame::UiFrame;

/// The most the test is planned to take; a frame that would pass it is not started.
const BUDGET_SECONDS: f32 = 1.5;
/// The layers of the first and of the largest frame.
const FIRST_LOAD: u32 = 8;
const MOST_LOAD: u32 = 1024;
/// A frame that costs this much more than an empty one is long enough to trust.
const ENOUGH_SECONDS: f32 = 0.06;
/// Below this difference a test that ran out of time has no figure.
const TRUSTED_SECONDS: f32 = 0.005;

/// The tier for a card that fills `gigapixels` billion blended pixels a second (our own figures).
pub fn tier_for_fill_rate(gigapixels: f32) -> QualityTier {
    match gigapixels {
        g if g < 2.0 => QualityTier::Low,
        g if g < 8.0 => QualityTier::Medium,
        g if g < 30.0 => QualityTier::High,
        _ => QualityTier::Ultra,
    }
}

/// The layers of the next frame after one of `load` layers took `took` seconds against `empty` for an empty one, `passed` seconds into the test;
/// `None` when the figure is good enough or the next frame would not fit the budget.
fn next_load(load: u32, took: f32, empty: f32, passed: f32) -> Option<u32> {
    let enough = took - empty >= ENOUGH_SECONDS;
    // A frame of twice the layers takes at most about twice as long.
    let fits = passed + 2.5 * took <= BUDGET_SECONDS;
    (!enough && fits && load < MOST_LOAD).then(|| load * 2)
}

impl Renderer {
    /// How many billion blended pixels a second the adapter fills, measured by drawing layers over the whole window into an offscreen picture and
    /// waiting until the GPU has finished each.
    ///
    /// # Errors
    /// A lost device, a renderer without a target, or a window of no size.
    pub fn measure_fill_rate(&mut self) -> Result<f32, RenderError> {
        let started = Instant::now();
        let mut frame = |load: u32| -> Result<f32, RenderError> {
            let mut layers = UiFrame::default();
            let all = Rect {
                x: -10_000.0,
                y: -10_000.0,
                w: 30_000.0,
                h: 30_000.0,
            };
            for _ in 0..load {
                layers.quad(all, Color([0.5, 0.5, 0.5, 0.02]));
            }
            let at = Instant::now();
            self.capture_ui_frame(Some(&layers), Color([0.0, 0.0, 0.0, 1.0]))?;
            Ok(at.elapsed().as_secs_f32())
        };
        // The first frame makes the pipelines; the second is what an empty one costs.
        frame(1)?;
        let empty = frame(1)?;
        let mut load = FIRST_LOAD;
        let mut took = frame(load)?;
        while let Some(more) = next_load(load, took, empty, started.elapsed().as_secs_f32()) {
            load = more;
            took = frame(load)?;
        }
        // Out of time with layers that cost next to nothing over an empty frame: that difference is noise, not a figure.
        if took - empty < TRUSTED_SECONDS && load < MOST_LOAD {
            return Err(RenderError::Device(
                "the frames are too slow or too uneven to measure".into(),
            ));
        }
        let (w, h) = self.pixel_size();
        let pixels = f64::from(w) * f64::from(h) * f64::from(load - 1);
        let seconds = f64::from((took - empty).max(0.000_5));
        Ok((pixels / seconds / 1e9) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_faster_card_gets_a_higher_tier() {
        assert_eq!(tier_for_fill_rate(0.2), QualityTier::Low);
        assert_eq!(tier_for_fill_rate(4.0), QualityTier::Medium);
        assert_eq!(tier_for_fill_rate(12.0), QualityTier::High);
        assert_eq!(tier_for_fill_rate(80.0), QualityTier::Ultra);
    }

    #[test]
    fn the_load_grows_until_the_figure_is_good_and_never_past_the_budget() {
        // too short to trust: double
        assert_eq!(next_load(8, 0.006, 0.005, 0.05), Some(16));
        // long enough: stop
        assert_eq!(next_load(64, 0.070, 0.005, 0.2), None);
        // a slow card: the next frame would pass the budget
        assert_eq!(next_load(8, 0.7, 0.65, 0.9), None);
        assert_eq!(next_load(MOST_LOAD, 0.006, 0.005, 0.2), None);
    }

    #[test]
    fn the_test_runs_on_whatever_adapter_there_is_and_ends_in_time() {
        let Ok(mut renderer) = Renderer::new_offscreen((640, 360)) else {
            return;
        };
        let at = Instant::now();
        let rate = renderer.measure_fill_rate().expect("a measurement");
        println!("fill rate {rate} Gpix/s in {:?}", at.elapsed());
        assert!(rate > 0.0 && rate.is_finite());
        assert!(at.elapsed().as_secs_f32() < 3.0);
    }
}
