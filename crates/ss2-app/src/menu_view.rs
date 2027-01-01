//! The menus in the original's look (T10-047): their pictures and fonts loaded from the install, the frame
//! `ss2_ui::menu_skin` draws turned into the renderer's commands, and which sound a menu input makes.
//!
//! Without game data (or with an install whose fonts cannot be read) nothing is loaded and the menus keep the
//! placeholder skin.

use std::collections::HashMap;

use ss2_render::{ImageHandle, Renderer, UiFrame, push_hud_frame};
use ss2_ui::Rect;
use ss2_ui::accessibility::AccessibilitySettings;
use ss2_ui::high_contrast;
use ss2_ui::hud::{HAlign, HudFrame, HudImage, PadPicture};
use ss2_ui::l10n::StringTable;
use ss2_ui::level_select::LevelsView;
use ss2_ui::menu_skin::{LayoutFont, MenuImage, MenuSkin};
use ss2_ui::pad_words;
use ss2_ui::profile_screen::ProfileView;
use ss2_ui::single_setup::SetupView;
use ss2_ui::slot_screen::SlotView;
use ss2_ui::statistics_screen::{Medal, StatisticsScreen};
use ss2_ui::{CANVAS_H, CANVAS_W, Canvas, Color, DrawList, Menu, ScreenId, UiInput, Vec2};
use ss2_vfs::Vfs;

use crate::hud_assets::{FontFile, NUMBER_FONT, load_font_or_older, read_texture, texture_name};

const TEXTURES: &str = "content/serioussam2/textures/menu";
const VERDANA: FontFile = FontFile {
    path: "content/serioussam2/fonts/seriousverdana_menu.fnt",
    older: "content/serioussam2/fonts/seriousverdana.fnt",
    line: 62,
};

const DIFFICULTIES: [&str; 5] = ["tourist", "easy", "normal", "hard", "serious"];

/// The texture of each picture, by the file's name in the menu textures.
fn pictures() -> impl Iterator<Item = (MenuImage, String)> {
    [
        (MenuImage::Background, "background_blue_pc"),
        (MenuImage::UpperBar, "upper_background_bar"),
        (MenuImage::LowerBar, "bottom_background_bar"),
        (MenuImage::Logo, "serioussam2logo"),
        (MenuImage::Sam, "sam_menu_pc"),
        (MenuImage::BoxCorner, "ingame_menu_corner"),
        (MenuImage::BoxTile, "ingame_menu_tile"),
        (MenuImage::ActiveTile, "active_item_tile"),
        (MenuImage::TextBoxCorner, "textbox_corner"),
        (MenuImage::TextBoxTile, "textbox_tile"),
        (MenuImage::TextBoxCornerFill, "textbox_corner_fill"),
        (MenuImage::TextBoxTileFill, "textbox_tile_fill"),
        (MenuImage::BarMarker, "bar_marker"),
        (MenuImage::Enter, "pc_enter"),
        (MenuImage::Esc, "pc_esc"),
        (MenuImage::Pad(PadPicture::A), "a_button"),
        (MenuImage::Pad(PadPicture::B), "b_button"),
        (MenuImage::Pad(PadPicture::X), "x_button"),
        (MenuImage::Pad(PadPicture::Y), "y_button"),
    ]
    .into_iter()
    .map(|(image, name)| (image, name.to_string()))
    .chain(Medal::ALL.map(|medal| (MenuImage::Medal(medal), medal.texture().to_string())))
    .chain(
        (0u8..)
            .zip(DIFFICULTIES)
            .map(|(i, name)| (MenuImage::Difficulty(i), format!("difficulty{name}"))),
    )
}

/// How large the bar's pictures of a PlayStation pad's buttons are made, in pixels.
const PAD_PIXELS: u32 = 64;

struct Assets {
    skin: MenuSkin,
    images: HashMap<HudImage, ImageHandle>,
}

impl Assets {
    fn load(renderer: &mut Renderer, vfs: &dyn Vfs) -> Result<Assets, String> {
        let mut images = HashMap::new();
        let mut font = |renderer: &mut Renderer, file, role: MenuImage| {
            let role = HudImage::Menu(role);
            load_font_or_older(renderer, vfs, file, role).map(|(font, handle, _)| {
                images.insert(role, handle);
                font
            })
        };
        let zurich = font(renderer, NUMBER_FONT, MenuImage::ZurichFont)?;
        let verdana = font(renderer, VERDANA, MenuImage::VerdanaFont)?;
        for (role, name) in pictures() {
            let path = format!("{TEXTURES}/{name}.tex");
            let uploaded = read_texture(vfs, &path).and_then(|image| {
                renderer
                    .create_image_named(&image, &texture_name(&path))
                    .map_err(|e| e.to_string())
            });
            match uploaded {
                Ok(handle) => {
                    images.insert(HudImage::Menu(role), handle);
                }
                Err(e) => tracing::warn!("menu picture not loaded: {e}"),
            }
        }
        for (button, image) in crate::pad_art::pictures(PAD_PIXELS) {
            match renderer.create_image(&image) {
                Ok(handle) => {
                    images.insert(HudImage::Menu(MenuImage::Pad(button)), handle);
                }
                Err(e) => tracing::warn!("a picture of a pad button was not made: {e}"),
            }
        }
        Ok(Assets {
            skin: MenuSkin::new(zurich, verdana),
            images,
        })
    }
}

/// Whether a player with a pad in his hands is shown its buttons: the bar draws a picture of each, so only where the
/// install has all four (`has` says which pictures it has).
fn pad_shown(pad: bool, has: impl Fn(HudImage) -> bool) -> bool {
    pad && [PadPicture::A, PadPicture::B, PadPicture::X, PadPicture::Y]
        .into_iter()
        .all(|button| has(HudImage::Menu(MenuImage::Pad(pad_words::picture(button)))))
}

/// The menus' assets and the frame built from them.
#[derive(Default)]
pub(crate) struct MenuView {
    /// The install's translations, given to the skin each time the assets are loaded.
    strings: StringTable,
    assets: Option<Assets>,
    /// Whether loading was tried (once per game folder).
    tried: bool,
    hud: HudFrame,
    frame: UiFrame,
    /// The high-contrast option (T10-010b).
    high_contrast: bool,
}

impl MenuView {
    /// Whether the pictures and fonts are still to be loaded (the first frame, and after another game folder).
    pub(crate) fn is_fresh(&self) -> bool {
        !self.tried
    }

    /// Load the pictures and fonts, the first time only.
    pub(crate) fn load(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs) {
        if self.tried {
            return;
        }
        self.tried = true;
        match Assets::load(renderer, vfs) {
            Ok(mut assets) => {
                assets.skin.set_strings(self.strings.clone());
                self.assets = Some(assets);
            }
            Err(e) => tracing::warn!("the menus keep the placeholder skin: {e}"),
        }
    }

    /// The translations the menus are written with from now on.
    pub(crate) fn set_strings(&mut self, strings: StringTable) {
        if let Some(assets) = &mut self.assets {
            assets.skin.set_strings(strings.clone());
        }
        self.strings = strings;
    }

    /// Forget the assets (another game folder was chosen).
    pub(crate) fn reset(&mut self, renderer: Option<&mut Renderer>) {
        if let (Some(renderer), Some(assets)) = (renderer, self.assets.take()) {
            for handle in assets.images.into_values() {
                renderer.destroy_image(handle);
            }
        }
        self.assets = None;
        self.tried = false;
    }

    /// Whether the button bar shows a pad's buttons (T10-166), where the install has their pictures. Says whether it
    /// does: the lines the level list and the settings write under their rows must name the same (T10-191), so
    /// they are told this and not the player's pad. Without the original's look nothing has pictures and the
    /// placeholder screens name the buttons in words, so the pad is passed on as it is.
    pub(crate) fn set_pad(&self, pad: bool) -> bool {
        let Some(assets) = &self.assets else {
            return pad;
        };
        let shown = pad_shown(pad, |image| assets.images.contains_key(&image));
        assets.skin.set_pad(shown);
        shown
    }

    /// The accessibility options the menus follow: the text size and the contrast.
    pub(crate) fn set_accessibility(&mut self, access: &AccessibilitySettings) {
        self.hud.text_scale = access.text_scale;
        self.high_contrast = access.high_contrast;
    }

    /// A frame of its own that draws as the menus' does.
    fn scratch(&self) -> HudFrame {
        HudFrame {
            text_scale: self.hud.text_scale,
            min_text: self.hud.min_text,
            ..HudFrame::default()
        }
    }

    /// The smallest text for a display at the system scale factor `dpi` in a window of `window` pixels (T10-057b).
    pub(crate) fn set_system_scale(&mut self, dpi: f32, window: (u32, u32)) {
        let pixels = crate::window_canvas(window.0, window.1).map_or(0.0, |c| c.scale);
        self.hud.min_text = if pixels > 0.0 {
            ss2_ui::scale::min_text_px(dpi) / pixels
        } else {
            0.0
        };
    }

    /// Tell the menus how big the window is: their backgrounds fill what it shows (T10-017b).
    pub(crate) fn set_window(&self, window: (u32, u32)) {
        let (Some(assets), Some(m)) = (&self.assets, crate::window_metrics(window.0, window.1))
        else {
            return;
        };
        assets.skin.set_visible_area(m.visible_area());
    }

    /// Whether the original's look can be drawn.
    pub(crate) fn ready(&self) -> bool {
        self.assets.is_some()
    }

    /// Build the frame of the menu's screen; `list` is what `menu` drew. `false` without assets.
    pub(crate) fn build_menu(&mut self, menu: &Menu, list: &DrawList, time: f32) -> bool {
        let Some(assets) = &self.assets else {
            return false;
        };
        self.hud.clear();
        if !assets.skin.draw(menu, time, &mut self.hud) {
            assets.skin.draw_list(list, &mut self.hud);
        }
        self.convert()
    }

    /// Build the frame of the level list in the original's look. `false` without assets.
    pub(crate) fn build_levels(&mut self, view: &LevelsView<'_>, time: f32) -> bool {
        let Some(assets) = &self.assets else {
            return false;
        };
        self.hud.clear();
        assets.skin.draw_levels(view, time, &mut self.hud);
        self.convert()
    }

    /// Build the frame of the single player settings in the original's look. `false` without assets.
    pub(crate) fn build_setup(&mut self, view: &SetupView<'_>, time: f32) -> bool {
        let Some(assets) = &self.assets else {
            return false;
        };
        self.hud.clear();
        assets.skin.draw_setup(view, time, &mut self.hud);
        self.convert()
    }

    /// Build the frame of the statistics screen in the original's look. `false` without assets.
    pub(crate) fn build_statistics(&mut self, screen: &StatisticsScreen) -> bool {
        let Some(assets) = &self.assets else {
            return false;
        };
        self.hud.clear();
        assets.skin.draw_statistics(screen, &mut self.hud);
        self.convert()
    }

    /// Build the frame of the save or load screen. `false` without assets.
    pub(crate) fn build_slots(&mut self, view: &SlotView<'_>, time: f32) -> bool {
        let Some(assets) = &self.assets else {
            return false;
        };
        self.hud.clear();
        assets.skin.draw_slots(view, time, &mut self.hud);
        self.convert()
    }

    /// Build the frame of the profile list. `false` without assets.
    pub(crate) fn build_profiles(&mut self, view: &ProfileView, time: f32) -> bool {
        let Some(assets) = &self.assets else {
            return false;
        };
        self.hud.clear();
        assets.skin.draw_profiles(view, time, &mut self.hud);
        self.convert()
    }

    /// Build the frame of the multiplayer screens (T10-150). `false` without assets.
    pub(crate) fn build_coop(&mut self, view: &ss2_ui::coop_menu::CoopView, time: f32) -> bool {
        let Some(assets) = &self.assets else {
            return false;
        };
        self.hud.clear();
        assets.skin.draw_coop(view, time, &mut self.hud);
        self.convert()
    }

    /// Show `picture` as the level picture of the save screens (the old one is destroyed).
    pub(crate) fn set_level_picture(
        &mut self,
        renderer: &mut Renderer,
        picture: Option<ImageHandle>,
    ) {
        let Some(assets) = &mut self.assets else {
            if let Some(handle) = picture {
                renderer.destroy_image(handle);
            }
            return;
        };
        let role = HudImage::Menu(MenuImage::Level);
        let old = match picture {
            Some(handle) => assets.images.insert(role, handle),
            None => assets.images.remove(&role),
        };
        if let Some(old) = old {
            renderer.destroy_image(old);
        }
    }

    fn convert(&mut self) -> bool {
        if self.high_contrast {
            high_contrast::frame(&mut self.hud);
        }
        self.frame.clear();
        if let Some(assets) = &self.assets {
            push_canvas_frame(&self.hud, assets, &mut self.frame);
        }
        true
    }

    /// Draw a label of the original's layout in `room` ([`MenuSkin::label`]). `false` without the menus' assets.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn label(
        &self,
        out: &mut UiFrame,
        text: &str,
        font: LayoutFont,
        room: Rect,
        align: HAlign,
        middle: bool,
        color: Color,
    ) -> bool {
        let Some(assets) = &self.assets else {
            return false;
        };
        let mut hud = self.scratch();
        (assets.skin).label(text, font, room, align, middle, color, &mut hud);
        if self.high_contrast {
            high_contrast::frame(&mut hud);
        }
        push_canvas_frame(&hud, assets, out);
        true
    }

    /// The height of a line of `font`, canvas units; 0 without the menus' assets.
    pub(crate) fn layout_line(&self, font: LayoutFont) -> f32 {
        self.assets
            .as_ref()
            .map_or(0.0, |a| a.skin.layout_line(font))
    }

    /// Draw more over the frame last built.
    pub(crate) fn draw_over(&mut self, draw: impl FnOnce(&Self, &mut UiFrame)) {
        let mut frame = std::mem::take(&mut self.frame);
        draw(self, &mut frame);
        self.frame = frame;
    }

    /// Write `text` in the menus' small font into `room`, a line `height` high, moved up by `up` canvas units and cut
    /// off at the room's edges. Returns the height of the whole text.
    pub(crate) fn paragraph(
        &self,
        out: &mut UiFrame,
        text: &str,
        room: Rect,
        height: f32,
        up: f32,
        color: Color,
    ) -> f32 {
        let Some(assets) = &self.assets else {
            return 0.0;
        };
        let mut hud = self.scratch();
        // Broken and spaced for the size the letters come out at.
        let drawn = hud.menu_line(height).0;
        let lines = assets.skin.small_lines(text, room.w, drawn);
        for (i, line) in lines.iter().enumerate() {
            let at = Vec2 {
                x: room.x,
                y: room.y - up + drawn * i as f32,
            };
            if at.y + drawn > room.y && at.y < room.y + room.h {
                (assets.skin).small_line(line, at, height, color, room.w, &mut hud);
            }
        }
        if self.high_contrast {
            high_contrast::frame(&mut hud);
        }
        out.push_clip(room);
        push_canvas_frame(&hud, assets, out);
        out.pop_clip();
        drawn * lines.len() as f32
    }

    /// The frame last built.
    pub(crate) fn frame(&self) -> &UiFrame {
        &self.frame
    }
}

/// `hud` is in canvas units already: the conversion's canvas is the identity.
fn push_canvas_frame(hud: &HudFrame, assets: &Assets, out: &mut UiFrame) {
    let Some(canvas) = Canvas::fit(CANVAS_W as u32, CANVAS_H as u32) else {
        return;
    };
    push_hud_frame(
        hud,
        &canvas,
        &|image| assets.images.get(&image).copied(),
        out,
    );
}

/// Where the menus stand: which screen and which row has the focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// A screen of the menu.
    Menu(ScreenId, Option<usize>),
    /// The level list.
    Levels(Option<String>),
    /// The save or load list, with the focused row.
    Slots(usize),
    /// The profile list, with the focused row.
    Profiles(usize),
}

/// The original's menu sounds.
pub(crate) const MOVE_SOUND: &str = "content/serioussam2/sounds/menu/move1.wav";
/// A line comes into the chat: what somebody says, and who joined or left (T10-180). The original's own sound for it.
pub(crate) const CHAT_SOUND: &str = "content/serioussam2/sounds/menu/score_instant.wav";
pub(crate) const SELECT_SOUND: &str = "content/serioussam2/sounds/menu/select2.wav";
pub(crate) const BACK_SOUND: &str = "content/serioussam2/sounds/menu/back2.wav";
/// The main menu's music (`Databases/MenuLayout.rsc`).
pub(crate) const MUSIC: &str = "content/serioussam2/music/menu/menu.ogg";

/// The sound `input` made when it took the menus from `before` to `after` (`None`: no menu is up). As in the
/// original a direction sounds on every press, whether or not anything changes, and so does Back, but where the
/// screen swallows it (`swallows_back`: the main menu and the yes/no popups, `docs/re/gui.md`).
pub(crate) fn click(
    before: Option<&Place>,
    after: Option<&Place>,
    input: UiInput,
    on_button: bool,
    swallows_back: bool,
) -> Option<&'static str> {
    use ss2_core::input::NavInput;
    let before = before?;
    let screen_changed = match (before, after) {
        (Place::Menu(a, _), Some(Place::Menu(b, _))) => a != b,
        (Place::Levels(_), Some(Place::Levels(_)))
        | (Place::Slots(_), Some(Place::Slots(_)))
        | (Place::Profiles(_), Some(Place::Profiles(_))) => false,
        _ => true,
    };
    match input {
        UiInput::Nav(NavInput::Back) => (!swallows_back).then_some(BACK_SOUND),
        UiInput::Nav(NavInput::Activate) => Some(SELECT_SOUND),
        UiInput::Nav(NavInput::Up | NavInput::Down | NavInput::Left | NavInput::Right) => {
            Some(MOVE_SOUND)
        }
        // A button that keeps the screen (a question, a cheat, a switch) sounds as well.
        UiInput::PointerReleased(_) => (screen_changed || on_button).then_some(SELECT_SOUND),
        UiInput::PointerMoved(_) => {
            (!screen_changed && Some(before) != after).then_some(MOVE_SOUND)
        }
        UiInput::PointerPressed(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use ss2_core::input::NavInput;

    use super::*;

    /// T10-191: without the pad buttons' pictures the bar shows the keys, so the lines under the lists must name keys.
    #[test]
    fn a_pad_is_shown_only_where_all_four_buttons_have_pictures() {
        let pictures = |wanted: &'static [PadPicture]| {
            move |image| {
                wanted
                    .iter()
                    .any(|b| image == HudImage::Menu(MenuImage::Pad(*b)))
            }
        };
        let all = &[PadPicture::A, PadPicture::B, PadPicture::X, PadPicture::Y];
        assert!(pad_shown(true, pictures(all)));
        assert!(!pad_shown(true, pictures(&[])));
        assert!(!pad_shown(true, pictures(&[PadPicture::A, PadPicture::B])));
        assert!(!pad_shown(false, pictures(all)));
        // No look of the original's loaded: the placeholder screens say it in words.
        assert!(MenuView::default().set_pad(true));
        assert!(!MenuView::default().set_pad(false));
    }

    #[test]
    fn inputs_sound_by_what_they_did() {
        let main = Place::Menu(ScreenId::Title, Some(0));
        let below = Place::Menu(ScreenId::Title, Some(1));
        let single = Place::Menu(ScreenId::SingleNew, Some(0));
        let down = UiInput::Nav(NavInput::Down);
        assert_eq!(
            click(Some(&main), Some(&below), down, false, false),
            Some(MOVE_SOUND)
        );
        assert_eq!(
            click(Some(&main), Some(&main), down, false, false),
            Some(MOVE_SOUND)
        );
        let enter = UiInput::Nav(NavInput::Activate);
        assert_eq!(
            click(Some(&main), Some(&single), enter, false, false),
            Some(SELECT_SOUND)
        );
        assert_eq!(
            click(Some(&main), None, enter, false, false),
            Some(SELECT_SOUND)
        );
        let back = UiInput::Nav(NavInput::Back);
        assert_eq!(
            click(Some(&single), Some(&main), back, false, false),
            Some(BACK_SOUND)
        );
        // The main menu and a yes/no popup swallow it, without a sound.
        assert_eq!(click(Some(&main), Some(&main), back, false, true), None);
        assert_eq!(click(None, Some(&main), enter, false, false), None);
        let up = UiInput::PointerReleased(ss2_ui::Vec2 { x: 0.0, y: 0.0 });
        assert_eq!(click(Some(&main), Some(&main), up, false, false), None);
        assert_eq!(
            click(Some(&main), Some(&main), up, true, false),
            Some(SELECT_SOUND)
        );
    }

    #[test]
    fn without_assets_nothing_is_built() {
        let mut view = MenuView::default();
        assert!(!view.ready());
        let setup = ss2_ui::single_setup::SetupScreen::new(Default::default(), "Jungle");
        assert!(!view.build_setup(&setup.view(), 0.0));
        let picker = ss2_ui::level_select::LevelPicker::new(Vec::new());
        assert!(!view.build_levels(&picker.view(), 0.0));
        assert!(view.frame().is_empty());
    }
}
