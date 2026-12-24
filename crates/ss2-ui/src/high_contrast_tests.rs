use super::*;
use crate::accessibility::contrast_ratio;
use crate::draw::{Quad, TextAlign, TextRun};
use crate::geometry::{Rect, Vec2};

fn rect() -> Rect {
    Rect {
        x: 10.0,
        y: 10.0,
        w: 16.0,
        h: 32.0,
    }
}

#[test]
fn letters_brighten_and_get_a_black_edge_and_shadows_and_fades_stay() {
    let mut out = HudFrame::default();
    let grey = Color([0.1, 0.1, 0.1, 0.5]);
    let navy = Color([0.0, 0.0, 0.5, 0.75]);
    out.image(HudImage::MessageFont, rect(), navy);
    out.image(HudImage::MessageFont, rect(), grey);
    out.image(HudImage::Health, rect(), grey);
    frame(&mut out);
    let tints: Vec<Color> = out
        .cmds
        .iter()
        .map(|c| match c {
            HudCmd::Image { tint, .. } => *tint,
            other => panic!("{other:?}"),
        })
        .collect();
    // The grey letter's two edges, the shadow, the letter, the heart.
    assert_eq!(tints.len(), 5);
    let black = |a| Color([0.0, 0.0, 0.0, a]);
    assert_eq!(&tints[..3], [black(0.5), black(0.5), black(0.75)]);
    assert!(contrast_ratio(rgb(tints[3]), [0.0; 3]) >= 6.99);
    assert_eq!(tints[3].0[3], 0.5);
    assert_eq!(tints[4], grey, "a picture that is no letter is left alone");
}

#[test]
fn boxes_and_bars_turn_solid_and_the_menu_picture_dims() {
    let mut out = HudFrame::default();
    out.quad(rect(), Color([0.0, 0.0, 0.0, 0.35]));
    out.quad(rect(), Color([1.0, 0.0, 0.0, 0.35]));
    out.image(HudImage::BarFillTile, rect(), Color([1.0, 0.0, 0.0, 0.6]));
    out.image(
        HudImage::Menu(MenuImage::Background),
        rect(),
        Color([1.0; 4]),
    );
    frame(&mut out);
    let colors: Vec<[f32; 4]> = out
        .cmds
        .iter()
        .map(|c| match c {
            HudCmd::Quad { color, .. } => color.0,
            HudCmd::Image { tint, .. } => tint.0,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(colors[0], [0.0, 0.0, 0.0, 0.7]);
    assert_eq!(colors[1], [1.0, 0.0, 0.0, 0.35]);
    assert_eq!(colors[2], [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(colors[3], [0.35, 0.35, 0.35, 1.0]);
}

#[test]
fn the_placeholder_screens_get_black_boxes_and_readable_text_on_the_focus() {
    let mut screen = DrawList::default();
    for (y, color) in [(0.0, theme::IDLE), (100.0, theme::FOCUSED)] {
        screen.quads.push(Quad {
            rect: Rect {
                x: 0.0,
                y,
                w: 200.0,
                h: 50.0,
            },
            color,
        });
        screen.texts.push(TextRun {
            pos: Vec2 {
                x: 100.0,
                y: y + 10.0,
            },
            text: "Play".into(),
            size: 24.0,
            color: theme::TEXT,
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
    }
    list(&mut screen);
    assert_eq!(screen.quads[0].color, Color([0.0, 0.0, 0.0, 1.0]));
    for (quad, text) in screen.quads.iter().zip(&screen.texts) {
        assert!(contrast_ratio(rgb(text.color), rgb(quad.color)) >= 6.99);
    }
}
