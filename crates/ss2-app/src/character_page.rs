//! What stands beside the list when a player chooses who to look like (T09-783): the character with the focus, turning,
//! and its story (the `.dsc` file next to its `.nfo`). Drawn by [`crate::loading_model`], as on the loading screen.
//!
//! Stand-in: the original has a page of pictures and a page for each character; here they are one.

use std::time::Instant;

use ss2_render::{Filter, ImageHandle, Renderer, UiFrame, UvRect};
use ss2_ui::{Color, Rect};

use crate::loading_model::{ModelInfo, ModelShow};
use crate::loading_screen::{SX, SY, WRITING, first_line};
use crate::menu_view::MenuView;
use crate::play::Levels;

/// Where the story is written and where the character stands, in the original's 640 by 480 units.
const STORY: [f32; 4] = [226.0, 120.0, 180.0, 266.0];
const FIGURE: [f32; 4] = [414.0, 114.0, 176.0, 272.0];
const PANEL: [f32; 4] = [220.0, 114.0, 370.0, 272.0];
const PANEL_COLOR: Color = Color([0.0, 6.0 / 255.0, 60.0 / 255.0, 0.55]);
/// The height of a line of the story, canvas units.
const LINE: f32 = 25.0;
/// The size of the picture, pixels.
const SIZE: (u32, u32) = (414, 480);
/// How near the camera is ([`ModelInfo::distance`]).
const DISTANCE: f32 = 0.78;

/// The character shown.
#[derive(Default)]
pub(crate) struct CharacterPage {
    /// The choice it is about; `None` while the page is not up.
    id: Option<String>,
    show: Option<ModelShow>,
    picture: Option<ImageHandle>,
    story: String,
    since: Option<Instant>,
}

fn rect([x, y, w, h]: [f32; 4]) -> Rect {
    Rect {
        x: x * SX,
        y: y * SY,
        w: w * SX,
        h: h * SY,
    }
}

impl CharacterPage {
    /// Show the character `id`, or nobody.
    pub(crate) fn set(&mut self, renderer: &mut Renderer, levels: &Levels, id: Option<&str>) {
        if self.id.as_deref() != id {
            if let Some(old) = self.picture.take() {
                renderer.destroy_image(old);
            }
            *self = Self::default();
            let (Some(id), Some(vfs)) = (id, levels.shared_vfs()) else {
                return;
            };
            self.id = Some(id.to_owned());
            self.since = Some(Instant::now());
            self.story = ss2_game::player_look::story(vfs.as_ref(), id);
            let look = ss2_game::player_look::find(vfs.as_ref(), id);
            self.show = look.and_then(|look| {
                let info = ModelInfo {
                    path: look.model,
                    clip: "Idle".to_owned(),
                    turns: true,
                    distance: DISTANCE,
                    name: look.name,
                };
                ModelShow::start(vfs, info, SIZE)
            });
        }
        if let Some(show) = &self.show
            && !show.update(renderer, &mut self.picture)
        {
            self.show = None;
        }
    }

    /// Whether the figure is drawn, or there is none.
    pub(crate) fn ready(&self) -> bool {
        self.show.is_none() || self.picture.is_some()
    }

    /// Draw it over the list's page.
    pub(crate) fn draw(&self, fonts: &MenuView, out: &mut UiFrame) {
        if self.id.is_none() {
            return;
        }
        out.quad(rect(PANEL), PANEL_COLOR);
        if let Some(picture) = self.picture {
            let white = Color([1.0; 4]);
            out.image_ex(picture, rect(FIGURE), UvRect::FULL, white, Filter::Linear);
        }
        let first = first_line(self.since);
        fonts.paragraph(out, &self.story, rect(STORY), LINE, first, WRITING);
    }
}
