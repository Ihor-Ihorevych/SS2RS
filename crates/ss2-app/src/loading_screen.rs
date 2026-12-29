//! The screen a level loads behind (T10-009b): the level's loading picture over the whole window, the loading
//! overlay and the game's logo, the progress bar, "Loading..." and the level's name, placed as the gadgets of
//! `Menus/CMSLoading.rsc` are (a 640 by 480 screen, stretched here to the 16:9 canvas).
//!
//! T10-046: on the right the level's own model in its frame with its name ([`crate::loading_model`]), on the left the
//! level's description. One that is longer than its box is moved with the two arrows above and below it, the up and
//! down keys, the cross of a gamepad or the wheel ([`Scroll`]); it never moves by itself, as in the original.
//!
//! Without game data (the test room) only the bar and the name are drawn.

use std::time::{Duration, Instant};

use ss2_platform_api::{GamepadButton, InputEvent, KeyCode, MouseButton, TouchPhase};
use ss2_render::{Filter, ImageHandle, Renderer, UiFrame, UvRect};
use ss2_ui::hud::HAlign;
use ss2_ui::loading;
use ss2_ui::menu_skin::LayoutFont;
use ss2_ui::{CANVAS_H, CANVAS_W, Color, Rect, Vec2};
use ss2_vfs::Vfs;

use crate::hud_assets::{read_texture, texture_name};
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
pub(crate) const WRITING: Color = Color([160.0 / 255.0, 166.0 / 255.0, 1.0, 1.0]);
/// The arrow above the description; the one below it is the same picture upside down.
const ARROW: &str = "Content/SeriousSam2/Textures/Menu/arrow_selectedV.tex";
const ARROWS: [[f32; 4]; 2] = [[160.0, 113.0, 64.0, 16.0], [160.0, 349.0, 64.0, 16.0]];
/// How far beside an arrow a click still counts; a finger is wider than a mouse.
const ARROW_ROOM: f32 = if cfg!(target_os = "android") {
    16.0
} else {
    3.0
};
/// How far one press moves the description, and how fast it goes there a second.
const SCROLL_STEP: f32 = 10.0;
const SCROLL_SPEED: f32 = 180.0;
/// An arrow or a key held for this long keeps the text moving.
const SCROLL_HOLD: Duration = Duration::from_millis(300);
/// How many presses a notch of the wheel is.
const WHEEL_STEPS: f32 = 3.0;
/// Where the labels stand.
const MODEL_NAME: [f32; 4] = [339.0, 326.0, 248.0, 32.0];
const CONTINUE_ROOM: [f32; 4] = [50.5, 393.0, 539.0, 32.0];
/// The size of the model's picture, pixels.
const MODEL_SIZE: (u32, u32) = if cfg!(target_os = "android") {
    (504, 369)
} else {
    (756, 553)
};

/// Canvas units per unit of the original's 640 by 480 screen, across and down.
pub(crate) const SX: f32 = CANVAS_W / 640.0;
pub(crate) const SY: f32 = CANVAS_H / 480.0;

/// The colour of "Loading..." (the layout's `CACDFF`).
const WHITE: Color = Color([1.0, 1.0, 1.0, 1.0]);

const CONTINUE: &str = if cfg!(target_os = "android") {
    "SS2RSLoading.Tap=Tap to continue"
} else {
    "ETRSLoadingFinished.MessagePC=Please press a key to continue"
};
/// What the bar says while the level loads.
const LOADING: &str = "ETRSSamProjectInstance.Loading=Loading...";

/// How far the description is moved up, in the original's units.
#[derive(Clone, Copy, Debug, Default)]
struct Scroll {
    at: f32,
    to: f32,
    /// How much of the text does not fit its box.
    over: f32,
    /// The direction held (1 is down the text), and since when.
    held: Option<(f32, Instant)>,
    /// When it last moved.
    moved: Option<Instant>,
}

impl Scroll {
    /// Move on by `steps`, down the text when positive. At the end a step of empty room is left under it.
    fn press(&mut self, steps: f32) {
        if self.over > 0.0 {
            self.to = (self.to + steps * SCROLL_STEP).max(0.0);
            if self.to > self.over {
                self.to = self.over + SCROLL_STEP;
            }
        }
    }

    /// A finger drags the text by `by` (the original's units, positive down the text): it follows the finger and stays where it
    /// is let go (T03-146).
    fn drag(&mut self, by: f32) {
        if self.over > 0.0 {
            self.at = (self.at + by).clamp(0.0, self.over);
            self.to = self.at;
            self.held = None;
        }
    }

    fn hold(&mut self, direction: f32, now: Instant) {
        self.press(direction);
        self.held = Some((direction, now));
    }

    /// The key or the arrow is let go: the text comes to rest at most a step further.
    fn release(&mut self) {
        self.held = None;
        self.to = (self.to).clamp(self.at - SCROLL_STEP, self.at + SCROLL_STEP);
    }

    fn step(&mut self, now: Instant) {
        if let Some((direction, since)) = self.held
            && now.duration_since(since) > SCROLL_HOLD
        {
            self.press(direction);
        }
        let passed = (self.moved.replace(now)).map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        let way = passed.min(0.1) * SCROLL_SPEED;
        self.at += (self.to - self.at).clamp(-way, way);
    }
}

/// What a finger on the loading screen came to (T03-146).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FingerAnswer {
    /// Not a finger of this screen's (one that landed before it, or that it does not follow).
    Ignored,
    /// The screen's: it scrolls the description or waits to see if it was a tap. Nothing starts.
    Taken,
    /// It landed and lifted without leaving its place: a tap.
    Tap,
}

/// The finger that is down on the screen: where it landed and where it was last, canvas units.
#[derive(Clone, Copy, Debug)]
struct Finger {
    id: u64,
    start: Vec2,
    last: Vec2,
    dragged: bool,
}

/// The `NAME` of a level or of its loading model in the language of `strings`; its English text without a table.
fn translated_name(strings: &ss2_ui::l10n::StringTable, tagged: &str) -> String {
    crate::play::display_name(&strings.translate(tagged.trim())).to_string()
}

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
    /// The level's name with its text key.
    title: String,
    model: Option<ModelInfo>,
    show: Option<ModelShow>,
    /// The model's picture, once there is one.
    model_picture: Option<ImageHandle>,
    arrow: Option<ImageHandle>,
    scroll: Scroll,
    /// The finger down on the screen, if one is (T03-146).
    touch: Option<Finger>,
    frame: UiFrame,
}

/// The picture of the first of `paths` that can be read, on the GPU.
pub(crate) fn upload(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    paths: &[&str],
) -> Option<ImageHandle> {
    for path in paths {
        match read_texture(vfs, path) {
            Ok(image) => match renderer.create_image_named(&image, &texture_name(path)) {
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
        self.scroll = Scroll::default();
        self.touch = None;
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
        if self.arrow.is_none() {
            self.arrow = upload(renderer, vfs, &[ARROW]);
        }
        self.pieces.get_or_insert_with(|| {
            PIECES.map(|(name, ..)| {
                let path = format!("Content/SeriousSam2/Textures/{name}.tex");
                upload(renderer, vfs, &[&path])
            })
        });
        self.description = levels.description_of(id);
        self.title = levels.tagged_name_of(id);
        self.model = levels.loading_model(id);
        self.show = (self.model.clone().zip(levels.shared_vfs()))
            .and_then(|(model, vfs)| ModelShow::start(vfs, model, MODEL_SIZE));
    }

    /// Take the model's newest picture.
    fn show_model(&mut self, renderer: &mut Renderer) {
        if let Some(show) = &self.show
            && !show.update(renderer, &mut self.model_picture)
        {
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

    /// Drop every picture, the ones kept between levels too: the game's files changed (other mods, another install).
    pub(crate) fn forget(&mut self, renderer: Option<&mut Renderer>) {
        if let Some(renderer) = renderer {
            self.leave(renderer);
            self.destroy_kept(renderer);
        }
        *self = Self::default();
    }

    /// Destroy the pictures kept between levels; their bytes on the card (4 a pixel).
    fn destroy_kept(&mut self, renderer: &mut Renderer) -> u64 {
        let pieces = self.pieces.take().into_iter().flatten().flatten();
        let kept = [self.overlay.take(), self.logo.take(), self.arrow.take()];
        let mut bytes = 0;
        for image in kept.into_iter().flatten().chain(pieces) {
            if let Some((w, h)) = renderer.image_size(image) {
                bytes += u64::from(w) * u64::from(h) * 4;
            }
            renderer.destroy_image(image);
        }
        bytes
    }

    /// T03-138: the phone is short of memory, and no level is loading: give back the pictures kept between levels
    /// (the frame, the logo, the arrows, the boxes). The next [`LoadingScreen::prepare`] reads them again, behind the
    /// screen it begins. The bytes on the card that were given back; 0 while the screen is up, which draws with them.
    pub(crate) fn give_back(&mut self, renderer: &mut Renderer) -> u64 {
        if self.is_up() {
            return 0;
        }
        self.destroy_kept(renderer)
    }

    /// Input for the description; `at` is where the mouse or the finger is, in canvas units.
    /// `true` when it moved the text or let it go.
    /// A description longer than its box, for tests.
    #[cfg(test)]
    pub(crate) fn overflow(&mut self) {
        self.scroll.over = 100.0;
    }

    /// Whether an arrow is held down.
    #[cfg(test)]
    pub(crate) fn arrow_held(&self) -> bool {
        self.scroll.held.is_some()
    }

    /// One report of a finger (T03-146). A finger that lands is not a press: the level starts when it **lifts** without having
    /// left its place (`slop`, canvas units), so that a finger put down to scroll the description does not start it. One that
    /// moves further drags the description (a text longer than its box; the arrows do the same), and lifts as nothing.
    pub(crate) fn finger(
        &mut self,
        id: u64,
        phase: TouchPhase,
        at: Vec2,
        slop: f32,
    ) -> FingerAnswer {
        match phase {
            // The newest finger is the one that is followed.
            TouchPhase::Started => {
                self.touch = Some(Finger {
                    id,
                    start: at,
                    last: at,
                    dragged: false,
                });
                FingerAnswer::Taken
            }
            TouchPhase::Moved => {
                let Some(finger) = self.touch.as_mut().filter(|f| f.id == id) else {
                    return FingerAnswer::Ignored;
                };
                let (dx, dy) = (at.x - finger.start.x, at.y - finger.start.y);
                finger.dragged |= dx.hypot(dy) > slop;
                if finger.dragged {
                    let step = at.y - finger.last.y;
                    self.scroll.drag(-step / SY);
                }
                finger.last = at;
                FingerAnswer::Taken
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                let Some(finger) = self.touch.filter(|f| f.id == id) else {
                    return FingerAnswer::Ignored;
                };
                self.touch = None;
                let tap = phase == TouchPhase::Ended && !finger.dragged;
                if tap {
                    FingerAnswer::Tap
                } else {
                    FingerAnswer::Taken
                }
            }
        }
    }

    pub(crate) fn scroll_event(&mut self, input: &InputEvent, at: Option<Vec2>) -> bool {
        if self.scroll.over <= 0.0 {
            return false;
        }
        let arrow = || {
            let p = at?;
            let on = |[x, y, w, h]: [f32; 4]| {
                let r = ARROW_ROOM;
                let room = rect(x - r, y - r, w + 2.0 * r, h + 2.0 * r);
                (room.x..room.x + room.w).contains(&p.x) && (room.y..room.y + room.h).contains(&p.y)
            };
            Some(if on(ARROWS[0]) {
                -1.0
            } else if on(ARROWS[1]) {
                1.0
            } else {
                return None;
            })
        };
        let (direction, pressed) = match *input {
            InputEvent::Key { key, pressed, .. } => match key {
                KeyCode::ArrowUp => (Some(-1.0), pressed),
                KeyCode::ArrowDown => (Some(1.0), pressed),
                _ => return false,
            },
            InputEvent::GamepadButton {
                button, pressed, ..
            } => match button {
                GamepadButton::DPadUp => (Some(-1.0), pressed),
                GamepadButton::DPadDown => (Some(1.0), pressed),
                _ => return false,
            },
            InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed,
            } => (arrow(), pressed),
            InputEvent::Touch { phase, .. } => match phase {
                TouchPhase::Started => (arrow(), true),
                TouchPhase::Moved => return false,
                _ => (None, false),
            },
            InputEvent::Scroll { dy, .. } => {
                self.scroll.press(-dy * WHEEL_STEPS);
                return true;
            }
            _ => return false,
        };
        if !pressed {
            let held = self.scroll.held.is_some();
            if held {
                self.scroll.release();
            }
            return held;
        }
        // A key held down repeats: it is held already.
        if let Some(direction) = direction
            && self.scroll.held.is_none_or(|(d, _)| d != direction)
        {
            self.scroll.hold(direction, Instant::now());
        }
        direction.is_some()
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
        strings: &ss2_ui::l10n::StringTable,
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
        self.build_panels(fonts, strings);
        let title = translated_name(strings, &self.title);
        let frame = &mut self.frame;
        for quad in loading::bar_quads(share) {
            frame.quad(quad.rect, quad.color);
        }
        let mut label = |text: &str, font, room: [f32; 4], align, middle, color| {
            let room = rect_of(room);
            if text.is_empty() || fonts.label(frame, text, font, room, align, middle, color) {
                return;
            }
            // Without the game's fonts.
            for run in loading::plain_label(text, room, align == HAlign::Right, color) {
                frame.text(run.pos, run.text, run.size, run.color, run.align);
            }
        };
        let (small, large) = (LayoutFont::Verdana, LayoutFont::Zurich);
        if asks {
            let middle = HAlign::Center;
            label(
                &strings.translate(CONTINUE),
                large,
                CONTINUE_ROOM,
                middle,
                true,
                WHITE,
            );
        } else {
            label(
                &strings.translate(LOADING),
                small,
                loading::MESSAGE_AT,
                HAlign::Right,
                false,
                loading::MESSAGE_COLOR,
            );
        }
        let name = if title.is_empty() { name } else { &title };
        label(name, large, loading::NAME_AT, HAlign::Right, false, WHITE);
    }

    /// The description's box and the model in its frame, each only when the level has one.
    fn build_panels(&mut self, fonts: &MenuView, strings: &ss2_ui::l10n::StringTable) {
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
            let (font, room) = (LayoutFont::VerdanaLarge, rect_of(MODEL_NAME));
            fonts.label(
                frame,
                &translated_name(strings, &model.name),
                font,
                room,
                HAlign::Center,
                true,
                WRITING,
            );
        }
        if text {
            self.scroll.step(Instant::now());
            let line = fonts.layout_line(LayoutFont::VerdanaLarge);
            let (room, up) = (rect_of(TEXT), self.scroll.at * SY);
            let height = fonts.paragraph(frame, &self.description, room, line, up, WRITING);
            self.scroll.over = height / SY - TEXT[3];
            if self.scroll.over > 0.0
                && let Some(arrow) = self.arrow
            {
                let turned = UvRect {
                    v0: UvRect::FULL.v1,
                    v1: UvRect::FULL.v0,
                    ..UvRect::FULL
                };
                for (at, uv) in ARROWS.into_iter().zip([UvRect::FULL, turned]) {
                    frame.image_ex(arrow, rect_of(at), uv, WHITE, Filter::Linear);
                }
            }
        }
    }

    /// For tests: keep a picture of 2 by 2 pixels in each place that is kept between levels, as `prepare` does.
    #[cfg(test)]
    pub(crate) fn keep_small_pictures(&mut self, renderer: &mut Renderer) {
        let picture = ss2_render::ImageRgba8 {
            width: 2,
            height: 2,
            pixels: vec![255; 16],
        };
        let mut one = || renderer.create_image(&picture).ok();
        self.overlay = one();
        self.logo = one();
        self.arrow = one();
        self.pieces = Some(PIECES.map(|_| one()));
    }

    /// For tests: how many pictures are kept between levels.
    #[cfg(test)]
    pub(crate) fn kept_pictures(&self) -> usize {
        let pieces = self.pieces.iter().flatten().flatten().count();
        pieces
            + [&self.overlay, &self.logo, &self.arrow]
                .iter()
                .filter(|p| p.is_some())
                .count()
    }

    /// Whether the pictures of a level being loaded are still held: its frame can be drawn.
    pub(crate) fn is_up(&self) -> bool {
        self.level.is_some()
    }

    /// The frame last built.
    pub(crate) fn frame(&self) -> &UiFrame {
        &self.frame
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_level_and_its_model_are_named_in_the_table_s_language() {
        let mut table = ss2_ui::l10n::StringTable::new();
        assert_eq!(translated_name(&table, "TTRS:1_1.Name=JUNGLE"), "JUNGLE");
        table.add_table("1_1.Name=DSCHUNGEL");
        assert_eq!(translated_name(&table, "TTRS:1_1.Name=JUNGLE"), "DSCHUNGEL");
        assert_eq!(translated_name(&table, " Docking Bay "), "Docking Bay");
    }

    use std::sync::Arc;

    use ss2_render::UiCommand;

    /// T03-138: the pictures kept between levels are given back when no level is loading, and not while one is.
    #[test]
    fn the_pictures_kept_between_levels_are_given_back_but_not_while_one_loads() {
        let _gpu = crate::test_frames::gpu_guard();
        let mut renderer = match ss2_render::Renderer::new_offscreen((64, 64)) {
            Ok(renderer) => renderer,
            Err(e) => {
                eprintln!("SKIPPED (no GPU adapter): {e}");
                return;
            }
        };
        let mut screen = LoadingScreen::default();
        screen.keep_small_pictures(&mut renderer);
        let images = renderer.image_count();
        assert_eq!(screen.kept_pictures(), 3 + PIECES.len());
        screen.level = Some("1_1".into());
        assert_eq!(
            screen.give_back(&mut renderer),
            0,
            "a screen that is up keeps them"
        );
        assert_eq!(screen.kept_pictures(), 3 + PIECES.len());
        screen.level = None;
        assert_eq!(
            screen.give_back(&mut renderer),
            (3 + PIECES.len() as u64) * 16,
            "2 by 2 pixels at 4 bytes each"
        );
        assert_eq!(screen.kept_pictures(), 0);
        assert_eq!(renderer.image_count(), images - 3 - PIECES.len());
        assert_eq!(
            screen.give_back(&mut renderer),
            0,
            "and nothing the second time"
        );
    }

    use super::*;
    use crate::play::{Loading, TEST_ROOM_ID};

    #[test]
    fn a_long_description_moves_only_when_told_and_stops_at_its_ends() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut s = Scroll {
            over: 60.0,
            ..Scroll::default()
        };
        for ms in (0..20_000).step_by(50) {
            s.step(at(ms));
        }
        assert_eq!(s.at, 0.0, "it waits for the player");
        s.step(at(20_000));
        s.hold(1.0, at(20_000));
        s.step(at(20_010));
        assert!(s.at > 0.0 && s.at < SCROLL_STEP, "it glides: {}", s.at);
        s.release();
        for ms in (20_050..21_000).step_by(50) {
            s.step(at(ms));
        }
        assert_eq!(s.at, SCROLL_STEP, "one press is one step");
        s.hold(1.0, at(21_000));
        for ms in (21_050..24_000).step_by(50) {
            s.step(at(ms));
        }
        assert_eq!(s.at, 60.0 + SCROLL_STEP, "held, it goes to the end");
        s.release();
        s.press(-100.0);
        for ms in (24_050..26_000).step_by(50) {
            s.step(at(ms));
        }
        assert_eq!(s.at, 0.0);
    }

    #[test]
    fn an_arrow_is_clicked_only_when_the_text_is_too_long() {
        let click = |pressed| InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        };
        let below = Some(Vec2 {
            x: 190.0 * SX,
            y: 356.0 * SY,
        });
        let mut screen = LoadingScreen::default();
        assert!(!screen.scroll_event(&click(true), below));
        screen.scroll.over = 50.0;
        assert!(!screen.scroll_event(&click(true), Some(Vec2 { x: 5.0, y: 5.0 })));
        assert!(!screen.scroll_event(&click(false), below));
        assert!(screen.scroll_event(&click(true), below));
        assert_eq!(screen.scroll.to, SCROLL_STEP);
        assert!(screen.scroll_event(&click(false), below));
    }

    /// T03-146: a finger put down on the loading screen starts nothing; it starts the level when it lifts in its place, and a drag
    /// along the description scrolls it instead.
    #[test]
    fn a_finger_starts_the_level_on_lift_and_a_drag_scrolls_the_description() {
        let at = |x: f32, y: f32| Vec2 { x, y };
        let slop = 20.0;
        let mut screen = LoadingScreen::default();
        // Down, a shake, up: a tap, and only at the lift.
        assert_eq!(
            screen.finger(1, TouchPhase::Started, at(300.0, 500.0), slop),
            FingerAnswer::Taken
        );
        assert_eq!(
            screen.finger(1, TouchPhase::Moved, at(305.0, 497.0), slop),
            FingerAnswer::Taken
        );
        assert_eq!(
            screen.finger(1, TouchPhase::Ended, at(305.0, 497.0), slop),
            FingerAnswer::Tap
        );
        assert_eq!(
            screen.finger(1, TouchPhase::Ended, at(305.0, 497.0), slop),
            FingerAnswer::Ignored,
            "once"
        );
        // A long description, dragged up: it reads on, and the lift is no tap.
        screen.scroll.over = 100.0;
        screen.finger(2, TouchPhase::Started, at(300.0, 500.0), slop);
        screen.finger(2, TouchPhase::Moved, at(300.0, 400.0), slop);
        assert!(screen.scroll.at > 40.0, "{}", screen.scroll.at);
        assert_eq!(screen.scroll.to, screen.scroll.at, "it stays where it is");
        // A drag back over the place it began is a drag still.
        screen.finger(2, TouchPhase::Moved, at(300.0, 500.0), slop);
        assert_eq!(screen.scroll.at, 0.0);
        assert_eq!(
            screen.finger(2, TouchPhase::Ended, at(300.0, 500.0), slop),
            FingerAnswer::Taken
        );
        // It never goes past the end of the text, and one the system took away is no tap.
        screen.finger(3, TouchPhase::Started, at(300.0, 900.0), slop);
        screen.finger(3, TouchPhase::Moved, at(300.0, 0.0), slop);
        assert_eq!(screen.scroll.at, 100.0);
        assert_eq!(
            screen.finger(3, TouchPhase::Cancelled, at(300.0, 0.0), slop),
            FingerAnswer::Taken
        );
        // A finger that landed before this screen is none of its business.
        assert_eq!(
            screen.finger(9, TouchPhase::Moved, at(1.0, 1.0), slop),
            FingerAnswer::Ignored
        );
    }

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
            &ss2_ui::l10n::StringTable::new(),
        );
        let commands = screen.frame().commands();
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, UiCommand::Quad(q) if (q.rect.w - CANVAS_W).abs() < 1.0 && q.color == loading::bar_quads(1.0)[2].color)),
            "the bar is full when the result is handed over"
        );
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, UiCommand::Text(t) if t.text == "Test room"))
        );
    }
}
