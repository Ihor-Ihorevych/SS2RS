//! The app's icon (T03-096): a lit bomb, our own drawing (`assets/app_icon.svg`). The window shows it on a PC. Android's
//! launcher takes pictures from the package instead: `ss2-android/res` holds them, made from the same drawing by the
//! ignored test below.

use ss2_platform::window::WindowIcon;

use crate::touch_art::draw_styled;

const DRAWING: &str = include_str!("../assets/app_icon.svg");
/// The window icon's side: Windows scales it for the title bar and the task bar.
const WINDOW_PIXELS: u32 = 128;

/// The icon for the window; `None` (logged) when it cannot be drawn.
pub(crate) fn window_icon() -> Option<WindowIcon> {
    // Without the square: a bomb by itself reads better at 16 pixels.
    let image = draw_styled(DRAWING, Some("#ground{display:none}"), WINDOW_PIXELS)
        .inspect_err(|e| tracing::warn!("no window icon: {e}"))
        .ok()?;
    Some(WindowIcon {
        rgba: image.pixels,
        side: image.width,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ss2_render::ImageRgba8;

    use super::*;

    /// Android's layers are 108 units wide, of which a launcher shows the middle 72 at most.
    const LAYER: u32 = 432;
    const SHOWN: u32 = 288;

    fn res() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ss2-android/res/mipmap-xxxhdpi")
    }

    /// The pictures of the package by file name.
    fn android_pictures() -> [(&'static str, ImageRgba8); 3] {
        let ground = draw_styled(DRAWING, Some("#bomb{display:none}"), LAYER).unwrap();
        let bomb = draw_styled(DRAWING, Some("#ground{display:none}"), SHOWN).unwrap();
        let mut front = ImageRgba8 {
            width: LAYER,
            height: LAYER,
            pixels: vec![0; (LAYER * LAYER * 4) as usize],
        };
        let edge = (LAYER - SHOWN) / 2;
        for y in 0..SHOWN {
            let from = (y * SHOWN * 4) as usize;
            let to = (((y + edge) * LAYER + edge) * 4) as usize;
            let row = (SHOWN * 4) as usize;
            front.pixels[to..to + row].copy_from_slice(&bomb.pixels[from..from + row]);
        }
        [
            ("ic_launcher_background.png", ground),
            ("ic_launcher_foreground.png", front),
            ("ic_launcher.png", draw_styled(DRAWING, None, 192).unwrap()),
        ]
    }

    #[test]
    #[ignore = "writes the pictures of the Android package after a change of the drawing"]
    fn write_the_android_pictures() {
        std::fs::create_dir_all(res()).unwrap();
        for (name, image) in android_pictures() {
            crate::screenshot::save_png(&res().join(name), &image).unwrap();
        }
    }

    #[test]
    fn the_android_pictures_are_the_drawing() {
        for (name, image) in android_pictures() {
            let file = std::fs::File::open(res().join(name)).unwrap();
            let mut reader = png::Decoder::new(std::io::BufReader::new(file))
                .read_info()
                .unwrap();
            assert_eq!(
                (reader.info().width, reader.info().height),
                (image.width, image.height)
            );
            let mut kept = vec![0; reader.output_buffer_size().unwrap()];
            let size = reader.next_frame(&mut kept).unwrap().buffer_size();
            assert_eq!(size, image.pixels.len(), "{name} is RGBA");
            // Only what is seen counts, and a rounding of the last bits does not.
            let off = kept
                .as_chunks::<4>()
                .0
                .iter()
                .zip(image.pixels.as_chunks::<4>().0)
                .filter(|(a, b)| {
                    a[3].abs_diff(b[3]) > 8
                        || (a[3] > 32 && (0..3).any(|c| a[c].abs_diff(b[c]) > 8))
                })
                .count();
            assert!(
                off < image.pixels.len() / 4 / 200,
                "{name}: {off} pixels differ; run the ignored test `write_the_android_pictures`"
            );
        }
    }

    #[test]
    fn the_window_icon_is_a_bomb_on_nothing() {
        let icon = window_icon().unwrap();
        let alpha = |x: u32, y: u32| icon.rgba[((y * icon.side + x) * 4 + 3) as usize];
        assert_eq!(alpha(0, 0), 0, "the corner is clear");
        assert_eq!(alpha(icon.side * 46 / 100, icon.side * 58 / 100), 255);
    }
}
