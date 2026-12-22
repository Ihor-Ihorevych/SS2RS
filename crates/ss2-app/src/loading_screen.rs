//! The screen a level loads behind (T10-009b): the level's loading picture over the whole window, the loading
//! overlay and the game's logo, the progress bar, "Loading..." and the level's name, placed as the gadgets of
//! `Menus/CMSLoading.rsc` are (a 640 by 480 screen, stretched here to the 16:9 canvas).
//!
//! Without game data (the test room) only the bar and the name are drawn.

use ss2_render::{Filter, ImageHandle, Renderer, UiFrame, UvRect};
use ss2_ui::{CANVAS_H, CANVAS_W, Color, Rect, TextAlign, Vec2};
use ss2_vfs::Vfs;

use crate::hud_assets::read_texture;
use crate::menu_view::MenuView;
use crate::play::Levels;

/// The picture of a level whose `.nfo` names none that can be read.
const DEFAULT_PICTURE: &str = "Content/SeriousSam2/Textures/LoadingScreens/Default.tex";
const OVERLAY: &str = "Content/SeriousSam2/Textures/Menu/LevelLoadingOverlay.tex";
const LOGO: &str = "Content/SeriousSam2/Textures/Menu/SeriousSam2Logo.tex";

/// Canvas units per unit of the original's 640 by 480 screen, across and down.
const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;

/// The bar's colour (the layout's `FFD800`; the window's target takes the values as they are).
const BAR: Color = Color([1.0, 216.0 / 255.0, 0.0, 1.0]);
/// The colour of "Loading..." (the layout's `CACDFF`).
const MESSAGE: Color = Color([202.0 / 255.0, 205.0 / 255.0, 1.0, 1.0]);
const WHITE: Color = Color([1.0, 1.0, 1.0, 1.0]);

/// The pictures on the GPU and the frame built from them.
#[derive(Default)]
pub(crate) struct LoadingScreen {
    /// The level `picture` was loaded for.
    level: Option<String>,
    picture: Option<ImageHandle>,
    overlay: Option<ImageHandle>,
    logo: Option<ImageHandle>,
    frame: UiFrame,
}

/// The picture of the first of `paths` that can be read, on the GPU.
fn upload(renderer: &mut Renderer, vfs: &dyn Vfs, paths: &[&str]) -> Option<ImageHandle> {
    for path in paths {
        match read_texture(vfs, path) {
            Ok(image) => match renderer.create_image(&image) {
                Ok(handle) => return Some(handle),
                Err(e) => tracing::warn!(error = %e, "loading picture not uploaded"),
            },
            Err(e) => tracing::warn!("loading picture not read: {e}"),
        }
    }
    None
}

/// The loading picture of level `id` on the GPU (T10-033: the picture of a save in the save and load lists).
pub(crate) fn level_picture(
    renderer: &mut Renderer,
    levels: &Levels,
    id: &str,
) -> Option<ImageHandle> {
    let vfs = levels.vfs()?;
    let named = levels.loading_picture(id)?;
    upload(renderer, vfs, &[&named, DEFAULT_PICTURE])
}

/// A rectangle given in the original's 640 by 480 units.
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x: x * SX,
        y: y * SY,
        w: w * SX,
        h: h * SY,
    }
}

impl LoadingScreen {
    /// Upload the pictures of the level being loaded, once per level.
    pub(crate) fn prepare(&mut self, renderer: &mut Renderer, levels: &Levels, id: &str) {
        if self.level.as_deref() == Some(id) {
            return;
        }
        self.level = Some(id.to_string());
        let Some(vfs) = levels.vfs() else {
            return;
        };
        if let Some(old) = self.picture.take() {
            renderer.destroy_image(old);
        }
        if let Some(named) = levels.loading_picture(id) {
            self.picture = upload(renderer, vfs, &[&named, DEFAULT_PICTURE]);
        }
        if self.overlay.is_none() {
            self.overlay = upload(renderer, vfs, &[OVERLAY]);
        }
        if self.logo.is_none() {
            self.logo = upload(renderer, vfs, &[LOGO]);
        }
    }

    /// Build the frame for the level called `name`, with the bar at `share` (0 to 1).
    /// With the menus' assets (`fonts`) the text is in the game's font.
    /// `visible` is what the window shows in canvas units (`ScreenMetrics::visible_area`): the picture and the
    /// overlay fill it on a wide window; `None` reads as the 16:9 reference area.
    pub(crate) fn build(
        &mut self,
        name: &str,
        share: f32,
        fonts: &MenuView,
        visible: Option<Rect>,
    ) {
        let area = visible.unwrap_or(Rect {
            x: 0.0,
            y: 0.0,
            w: CANVAS_W,
            h: CANVAS_H,
        });
        let frame = &mut self.frame;
        frame.clear();
        let mut image = |handle: Option<ImageHandle>, at: Rect| {
            if let Some(handle) = handle {
                frame.image_ex(handle, at, UvRect::FULL, WHITE, Filter::Linear);
            }
        };
        image(
            self.picture,
            Rect {
                x: area.x,
                w: area.w,
                ..rect(0.0, 0.0, 640.0, 480.0)
            },
        );
        // The overlay starts a little left of the screen in the layout.
        image(
            self.overlay,
            Rect {
                x: area.x - 5.0 * SX,
                w: area.w + 5.0 * SX,
                ..rect(-5.0, 72.0, 645.0, 310.0)
            },
        );
        // The logo keeps its shape on the wide screen, centred where the layout has it.
        let (w, h) = (335.0 * SY, 91.0 * SY);
        image(
            self.logo,
            Rect {
                x: (9.0 + 335.0 / 2.0) * SX - w / 2.0,
                y: 17.0 * SY,
                w,
                h,
            },
        );
        let mut bar = rect(0.0, 384.0, 640.0, 11.0);
        bar.w *= share.clamp(0.0, 1.0);
        frame.quad(bar, BAR);
        let mut label = |text: String, x: f32, y: f32, size: f32, color: Color| {
            let pos = Vec2 {
                x: x * SX,
                y: y * SY,
            };
            if fonts.centered_line(frame, &text, pos, size * 1.25, color) {
                return;
            }
            let shadow = Vec2 {
                x: pos.x + 3.0,
                y: pos.y + 3.0,
            };
            let black = Color([0.0, 0.0, 0.0, 1.0]);
            frame.text(shadow, text.clone(), size, black, TextAlign::Center);
            frame.text(pos, text, size, color, TextAlign::Center);
        };
        label("Loading...".to_string(), 460.0, 398.0, 36.0, MESSAGE);
        label(name.to_string(), 320.0, 422.0, 54.0, WHITE);
    }

    /// The frame last built.
    pub(crate) fn frame(&self) -> &UiFrame {
        &self.frame
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ss2_render::UiCommand;

    use super::*;
    use crate::play::{Loading, TEST_ROOM_ID};

    #[test]
    fn without_game_data_the_bar_and_the_name_are_drawn() {
        let levels = Arc::new(Levels::new(None));
        let mut loading = Loading::start(levels, TEST_ROOM_ID, Default::default());
        while loading.poll(0.05).is_none() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let mut screen = LoadingScreen::default();
        screen.build(
            &loading.name,
            loading.displayed(),
            &MenuView::default(),
            None,
        );
        let commands = screen.frame().commands();
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, UiCommand::Quad(q) if (q.rect.w - CANVAS_W).abs() < 1.0)),
            "the bar is full when the result is handed over"
        );
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, UiCommand::Text(t) if t.text == "Test room"))
        );
    }
}
