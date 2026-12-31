//! The pictures of a PlayStation pad's four buttons (T10-207): our own drawings, as the original has an Xbox pad's only.

use ss2_render::ImageRgba8;
use ss2_ui::hud::PadPicture;

/// The buttons, the colour of each one's sign and the sign itself, in a view box of 64.
const SIGNS: [(PadPicture, &str, &str); 4] = [
    (PadPicture::Cross, "#9db8f2", "M22 22L42 42M42 22L22 42"),
    (
        PadPicture::Circle,
        "#f28a86",
        "M32 20A12 12 0 1 0 32 44A12 12 0 1 0 32 20Z",
    ),
    (PadPicture::Square, "#e8a3d6", "M22 22H42V42H22Z"),
    (PadPicture::Triangle, "#7fd6b4", "M32 18L45 41H19Z"),
];

/// Each of the four, `size` pixels a side. One that cannot be drawn is logged and left out: the menus show the keys then.
pub(crate) fn pictures(size: u32) -> Vec<(PadPicture, ImageRgba8)> {
    SIGNS
        .iter()
        .filter_map(|(button, colour, sign)| {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">
<circle cx="32" cy="32" r="29" fill="#1b2130" stroke="#8e9ab5" stroke-width="3"/>
<path d="{sign}" fill="none" stroke="{colour}" stroke-width="5.5" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##
            );
            crate::touch_art::draw_styled(&svg, None, size)
                .inspect_err(|e| tracing::warn!("the picture of a pad button was not made: {e}"))
                .ok()
                .map(|image| (*button, image))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_one_for_every_button_whose_picture_is_an_xbox_pads() {
        let made = pictures(32);
        ss2_ui::pad_words::with_playstation(true, || {
            for button in [PadPicture::A, PadPicture::B, PadPicture::X, PadPicture::Y] {
                let theirs = ss2_ui::pad_words::picture(button);
                let (_, image) = made.iter().find(|(b, _)| *b == theirs).expect("drawn");
                assert_eq!((image.width, image.height), (32, 32));
                assert!(image.pixels.chunks(4).any(|p| p[3] == 255));
            }
        });
    }
}
