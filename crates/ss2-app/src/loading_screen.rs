//! The screen a level loads behind (T10-009b): the level's loading picture over the whole window, the loading
//! overlay and the game's logo, the progress bar, "Loading..." and the level's name, placed as the gadgets of
//! `Menus/CMSLoading.rsc` are (a 640 by 480 screen, stretched here to the 16:9 canvas).
//!
//! T10-046: on the right the level's own model in its frame with its name ([`crate::loading_model`]), on the left the
//! level's description. One that is longer than its box moves up by itself after a while (stand-in: the original has
//! two arrows to click).
//!
//! Without game data (the test room) only the bar and the name are drawn.

use std::time::Instant;

use ss2_render::{Filter, ImageHandle, Renderer, UiFrame, UvRect};
use ss2_ui::{CANVAS_H, CANVAS_W, Color, Rect, TextAlign, Vec2};
use ss2_vfs::Vfs;

use crate::hud_assets::read_texture;
use crate::loading_model::{ModelInfo, ModelShow};
use crate::menu_view::MenuView;
use crate::play::Levels;

/// The picture of a level whose `.nfo` names none that can be read.
const DEFAULT_PICTURE: &str = "Content/SeriousSam2/Textures/LoadingScreens/Default.tex";
const OVERLAY: &str = "Content/SeriousSam2/Textures/Menu/LevelLoadingOverlay.tex";
const LOGO: &str = "Content/SeriousSam2/Textures/Menu/SeriousSam2Logo.tex";

/// The pictures of the description's box and the model's frame: the file, its place on the original's screen, and
/// whether it is mirrored.
const PIECES: [(&str, [f32; 4], bool); 9] = [
    ("Menu/InGame_Menu_corner", [36.0, 128.0, 64.0, 222.0], false),
    ("Menu/InGame_Menu_tile", [100.0, 128.0, 236.0, 222.0], false),
    (CORNER, [334.0, 334.0, 32.0, 32.0], false),
    (CORNER, [558.0, 334.0, 32.0, 32.0], true),
    (
        "Interface/Netricsa/Netricsa_TextBox_Tile_H",
        [365.0, 334.0, 194.0, 32.0],
        false,
    ),
    (TILE, [334.0, 135.0, 32.0, 200.0], false),
    (TILE, [558.0, 135.0, 32.0, 200.0], true),
    (FADE, [334.0, 103.1, 32.0, 32.0], false),
    (FADE, [558.0, 85.0, 32.0, 50.0], true),
];
const CORNER: &str = "Interface/Netricsa/Netricsa_TextBox_Corner_Sq";
const TILE: &str = "Interface/Netricsa/Netricsa_TextBox_Tile";
const FADE: &str = "Menu/ExtraMenu_TextBox_Tile_V";
/// How many of [`PIECES`] are the description's box, and its colour's alpha.
const BOX_PIECES: usize = 2;
const BOX_ALPHA: f32 = 200.0 / 255.0;
/// Where the description is written, and where the model stands.
const TEXT: [f32; 4] = [60.0, 144.0, 272.0, 190.0];
const MODEL: [f32; 4] = [337.0, 93.0, 252.0, 246.0];
/// The dark foil behind the model: its place, and its colour at the bottom; it is clear at the top.
const FOIL: [f32; 4] = [337.0, 93.0, 250.0, 269.0];
const FOIL_COLOR: [f32; 4] = [0.0, 6.0 / 255.0, 60.0 / 255.0, 180.0 / 255.0];
const FOIL_STRIPS: usize = 48;
/// The colour of the description and the model's name (the layout's `A0A6FF`).
const WRITING: Color = Color([160.0 / 255.0, 166.0 / 255.0, 1.0, 1.0]);
/// The height of a line of the description and of the model's name, canvas units.
const LINE: f32 = 29.0;
const NAME: f32 = 36.0;
/// A description that is too long stands still this long, then moves a line in this time.
const READ_FIRST: f32 = 12.0;
const LINE_SECONDS: f32 = 2.5;
/// The size of the model's picture, pixels.
const MODEL_SIZE: (u32, u32) = if cfg!(target_os = "android") {
    (504, 369)
} else {
    (756, 553)
};

/// Canvas units per unit of the original's 640 by 480 screen, across and down.
const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;

/// The bar's colour (the layout's `FFD800`; the window's target takes the values as they are).
const BAR: Color = Color([1.0, 216.0 / 255.0, 0.0, 1.0]);
/// The colour of "Loading..." (the layout's `CACDFF`).
const MESSAGE: Color = Color([202.0 / 255.0, 205.0 / 255.0, 1.0, 1.0]);
const WHITE: Color = Color([1.0, 1.0, 1.0, 1.0]);

const CONTINUE: &str = if cfg!(target_os = "android") {
    "Tap to continue"
} else {
    "Please press a key to continue"
};

/// The pictures on the GPU and the frame built from them.
#[derive(Default)]
pub(crate) struct LoadingScreen {
    /// The level `picture` was loaded for.
    level: Option<String>,
    picture: Option<ImageHandle>,
    overlay: Option<ImageHandle>,
    logo: Option<ImageHandle>,
    pieces: Option<[Option<ImageHandle>; PIECES.len()]>,
    description: String,
    model: Option<ModelInfo>,
    show: Option<ModelShow>,
    /// The model's picture, once there is one.
    model_picture: Option<ImageHandle>,
    /// Since when it is up.
    since: Option<Instant>,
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

fn rect_of([x, y, w, h]: [f32; 4]) -> Rect {
    rect(x, y, w, h)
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
            self.show_model(renderer);
            return;
        }
        self.leave(renderer);
        self.level = Some(id.to_string());
        self.since = Some(Instant::now());
        let Some(vfs) = levels.vfs() else {
            return;
        };
        if let Some(named) = levels.loading_picture(id) {
            self.picture = upload(renderer, vfs, &[&named, DEFAULT_PICTURE]);
        }
        if self.overlay.is_none() {
            self.overlay = upload(renderer, vfs, &[OVERLAY]);
        }
        if self.logo.is_none() {
            self.logo = upload(renderer, vfs, &[LOGO]);
        }
        self.pieces.get_or_insert_with(|| {
            PIECES.map(|(name, ..)| {
                let path = format!("Content/SeriousSam2/Textures/{name}.tex");
                upload(renderer, vfs, &[&path])
            })
        });
        self.description = levels.description_of(id);
        self.model = levels.loading_model(id);
        self.show = (self.model.clone().zip(levels.shared_vfs()))
            .and_then(|(model, vfs)| ModelShow::start(vfs, model, MODEL_SIZE));
    }

    /// Take the model's newest picture.
    fn show_model(&mut self, renderer: &mut Renderer) {
        let Some(picture) = self.show.as_ref().and_then(ModelShow::take) else {
            return;
        };
        let taken = match self.model_picture {
            Some(handle) => renderer.update_image(handle, &picture),
            None => (renderer.create_image(&picture)).map(|h| self.model_picture = Some(h)),
        };
        if let Err(e) = taken {
            tracing::warn!(error = %e, "the loading model's picture is not shown");
            self.show = None;
        }
    }

    /// The screen is gone: let go of the model and the level's picture.
    pub(crate) fn leave(&mut self, renderer: &mut Renderer) {
        if self.level.take().is_none() {
            return;
        }
        (self.show, self.model) = (None, None);
        for image in [self.model_picture.take(), self.picture.take()]
            .into_iter()
            .flatten()
        {
            renderer.destroy_image(image);
        }
    }

    /// Build the frame for the level called `name`, with the bar at `share` (0 to 1).
    /// With the menus' assets (`fonts`) the text is in the game's font.
    /// `asks`: the level is ready and waits for the player's key.
    /// `visible` is what the window shows in canvas units (`ScreenMetrics::visible_area`): the picture and the
    /// overlay fill it on a wide window; `None` reads as the 16:9 reference area.
    pub(crate) fn build(
        &mut self,
        name: &str,
        share: f32,
        asks: bool,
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
        self.build_panels(fonts);
        let frame = &mut self.frame;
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
        if asks {
            label(CONTINUE.to_string(), 320.0, 397.0, 36.0, WHITE);
        } else {
            label("Loading...".to_string(), 460.0, 398.0, 36.0, MESSAGE);
        }
        label(name.to_string(), 320.0, 422.0, 54.0, WHITE);
    }

    /// The description's box and the model in its frame, each only when the level has one.
    fn build_panels(&mut self, fonts: &MenuView) {
        let frame = &mut self.frame;
        let (text, model) = (!self.description.is_empty(), self.model.is_some());
        if model {
            let foil = rect_of(FOIL);
            let h = foil.h / FOIL_STRIPS as f32;
            for i in 0..FOIL_STRIPS {
                let [r, g, b, a] = FOIL_COLOR;
                let a = a * (i as f32 + 0.5) / FOIL_STRIPS as f32;
                let strip = Rect {
                    y: foil.y + h * i as f32,
                    h,
                    ..foil
                };
                frame.quad(strip, Color([r, g, b, a]));
            }
        }
        for (i, (_, at, mirrored)) in PIECES.iter().enumerate() {
            let own = i < BOX_PIECES;
            let handle = self.pieces.as_ref().and_then(|p| p[i]);
            if let Some(handle) = handle.filter(|_| if own { text } else { model }) {
                let color = Color([1.0, 1.0, 1.0, if own { BOX_ALPHA } else { 1.0 }]);
                let uv = if *mirrored {
                    UvRect {
                        u0: UvRect::FULL.u1,
                        u1: UvRect::FULL.u0,
                        ..UvRect::FULL
                    }
                } else {
                    UvRect::FULL
                };
                frame.image_ex(handle, rect_of(*at), uv, color, Filter::Linear);
            }
        }
        if let Some(picture) = self.model_picture {
            frame.image_ex(picture, rect_of(MODEL), UvRect::FULL, WHITE, Filter::Linear);
        }
        if let Some(model) = &self.model {
            let at = Vec2 {
                x: 463.0 * SX,
                y: 342.0 * SY - NAME / 2.0,
            };
            fonts.small_centered(frame, &model.name, at, NAME, WRITING, 248.0 * SX);
        }
        if text {
            let shown = self.since.map_or(0.0, |s| s.elapsed().as_secs_f32());
            let first = ((shown - READ_FIRST).max(0.0) / LINE_SECONDS) as usize;
            fonts.paragraph(
                frame,
                &self.description,
                rect_of(TEXT),
                LINE,
                first,
                WRITING,
            );
        }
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
            false,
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
