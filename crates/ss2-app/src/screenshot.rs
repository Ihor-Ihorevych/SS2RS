//! Encode offscreen menu screenshots and in-window captures as PNG.

use std::fs::File;
use std::io::BufWriter;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ss2_core::input::NavInput;
use ss2_core::settings::Settings;
use ss2_render::{ImageRgba8, Renderer};
use ss2_ui::level_select::LevelPicker;
use ss2_ui::{DrawList, Menu, ScreenId, UiInput, theme};

use crate::level_session::{GameData, data_dir};
use crate::menu_view::MenuView;
use crate::play::Levels;

/// Render `screen` (`None`: the level list) at `size` into `out` (PNG, RGBA). With the game's data
/// (`SS2_DATA_DIR`, or an install that is found) the menus are the original's, else the placeholder's.
pub fn take(screen: Option<ScreenId>, out: &Path, size: (u32, u32)) -> Result<(), String> {
    let mut renderer = Renderer::new_offscreen(size).map_err(|e| e.to_string())?;
    let game = data_dir(None).and_then(|dir| GameData::open(&dir)).ok();
    let mut view = MenuView::default();
    if let Some(game) = &game {
        view.load(&mut renderer, game.vfs());
    }
    let mut menu = Menu::new(Settings::default());
    menu.set_original(view.ready());
    let Some(screen) = screen else {
        let mut list = DrawList::default();
        LevelPicker::new(Levels::new(game).entries()).draw(&mut list);
        let image = if view.build_list(&list) {
            renderer.render_frame_to_image(view.frame(), theme::BACKGROUND)
        } else {
            renderer.render_to_image(&list, theme::BACKGROUND)
        };
        return save_png(out, &image.map_err(|e| e.to_string())?);
    };
    match screen {
        ScreenId::Main | ScreenId::Title => {}
        ScreenId::MainContinue => menu.set_can_continue(true),
        ScreenId::SingleNew | ScreenId::SingleContinue | ScreenId::Difficulty => {
            menu.set_original(true);
            menu.set_can_continue(screen == ScreenId::SingleContinue);
            menu.handle(UiInput::Nav(NavInput::Activate));
            if screen == ScreenId::Difficulty {
                // New Game is the first row without a saved game.
                menu.handle(UiInput::Nav(NavInput::Activate));
            }
        }
        ScreenId::Options => {
            menu.handle(UiInput::Nav(NavInput::Down));
            menu.handle(UiInput::Nav(NavInput::Activate));
            // The screen the player gets (T04-052): the tabbed one, built from the defaults.
            let keys = crate::controls::KeyMap::standard();
            if let Some(panel) = crate::options::panel(
                &ss2_game::settings::GameSettings::default(),
                &crate::options::resolutions(&[]),
                &keys,
                &keys,
            ) {
                menu.set_options_panel(panel);
                // A diagnostic: `SS2_SHOT_OPTIONS_TAB` is how many tabs to the right of the first, `SS2_SHOT_OPTIONS_DOWN` how many rows
                // down the focus goes after that.
                let count = |name: &str| {
                    std::env::var(name)
                        .ok()
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(0)
                };
                for _ in 0..count("SS2_SHOT_OPTIONS_TAB") {
                    menu.handle(UiInput::Nav(NavInput::Right));
                }
                let down = count("SS2_SHOT_OPTIONS_DOWN");
                for _ in 0..down {
                    menu.handle(UiInput::Nav(NavInput::Down));
                }
            }
        }
        ScreenId::Pause | ScreenId::PauseOriginal => menu.open_pause(),
        ScreenId::About => {
            // About is the fourth row of the original's main menu as of the placeholder's.
            menu.handle(UiInput::Nav(NavInput::Down));
            menu.handle(UiInput::Nav(NavInput::Down));
            menu.handle(UiInput::Nav(NavInput::Down));
            menu.handle(UiInput::Nav(NavInput::Activate));
        }
        ScreenId::GameOver => menu.open_game_over(),
    }
    let list = menu.draw();
    // A quarter of a second: the focused item at its brightest.
    let image = if view.build_menu(&menu, &list, 0.25) {
        renderer.render_frame_to_image(view.frame(), theme::BACKGROUND)
    } else {
        renderer.render_to_image(&list, theme::BACKGROUND)
    };
    save_png(out, &image.map_err(|e| e.to_string())?)
}

/// Write `image` to `out` as a PNG, creating the folder; an existing file is replaced.
pub fn save_png(out: &Path, image: &ImageRgba8) -> Result<(), String> {
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let file = File::create(out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    write_png(file, image, out)
}

/// Write a capture to a new file without overwriting an existing screenshot.
pub fn save_interactive(dir: &Path, image: &ImageRgba8) -> Result<PathBuf, String> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    save_interactive_at(dir, image, timestamp)
}

fn save_interactive_at(dir: &Path, image: &ImageRgba8, timestamp: u128) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    for sequence in 1..=u32::MAX {
        let out = dir.join(format!("ss2rs-{timestamp}-{sequence}.png"));
        match File::options().write(true).create_new(true).open(&out) {
            Ok(file) => {
                let result = write_png(file, image, &out);
                if result.is_err() {
                    let _ = std::fs::remove_file(&out);
                }
                return result.map(|()| out);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("cannot create {}: {e}", out.display())),
        }
    }
    Err(format!("no screenshot name available in {}", dir.display()))
}

fn write_png(file: File, image: &ImageRgba8, out: &Path) -> Result<(), String> {
    let mut encoder = png::Encoder::new(BufWriter::new(file), image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| {
            writer.write_image_data(&image.pixels)?;
            writer.finish()
        })
        .map_err(|e| format!("cannot write {}: {e}", out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_time_captures_get_distinct_pngs_without_overwriting() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("screenshots");
        let mut image = ImageRgba8 {
            width: 1,
            height: 1,
            pixels: vec![12, 34, 56, 255],
        };
        let first = save_interactive_at(&folder, &image, 123).unwrap();
        image.pixels[0] = 78;
        let second = save_interactive_at(&folder, &image, 123).unwrap();
        assert_ne!(first, second);

        for (path, first_channel) in [(first, 12), (second, 78)] {
            assert_eq!(path.parent(), Some(folder.as_path()));
            assert_eq!(path.extension().unwrap(), "png");
            let file = std::io::BufReader::new(File::open(path).unwrap());
            let mut decoder = png::Decoder::new(file).read_info().unwrap();
            let mut pixels = [0; 4];
            decoder.next_frame(&mut pixels).unwrap();
            assert_eq!(pixels, [first_channel, 34, 56, 255]);
        }
    }
}
