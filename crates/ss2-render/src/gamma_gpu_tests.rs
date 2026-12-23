//! GPU test of the display gamma ramp (T04-107): the shipped values change nothing, a raised gamma brightens the
//! middle tones, and the pass agrees with the table of [`GammaRamp::map`]. Skips when there is no GPU adapter.

use ss2_ui::{Color, Rect};

use crate::gpu::gpu_test_guard;
use crate::{GammaRamp, RenderError, Renderer, UiFrame};

fn offscreen() -> Option<Renderer> {
    match Renderer::new_offscreen((1920, 1080)) {
        Ok(r) => Some(r),
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            None
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    }
}

fn frame() -> UiFrame {
    let mut f = UiFrame::new();
    for (i, grey) in [0.2f32, 0.5, 0.8].into_iter().enumerate() {
        f.quad(
            Rect {
                x: 100.0 * (i as f32 + 1.0),
                y: 100.0,
                w: 50.0,
                h: 50.0,
            },
            Color([grey, grey, grey, 1.0]),
        );
    }
    f
}

fn grey_at(r: &mut Renderer, i: u32) -> [u8; 4] {
    let out = r
        .render_frame_to_image(&frame(), Color([0.0, 0.0, 0.0, 1.0]))
        .unwrap();
    let at = ((120 * out.width + 100 * (i + 1) + 20) * 4) as usize;
    out.pixels[at..at + 4].try_into().unwrap()
}

/// T10-010b: the colour correction works in linear light, leaves greys alone and moves the other colours.
#[test]
fn the_colour_correction_moves_colours_and_not_greys() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let plain = grey_at(&mut r, 1);
    // Half of red goes to green; every row but the second is the identity.
    let half = [[1.0, 0.0, 0.0], [0.5, 0.5, 0.0], [0.0, 0.0, 1.0]];
    r.set_color_correction(Some(half));
    let grey = grey_at(&mut r, 1);
    assert!(
        grey.iter().zip(plain).all(|(&a, b)| a.abs_diff(b) <= 1),
        "{plain:?} {grey:?}"
    );
    let red = |r: &mut Renderer| {
        let out = r
            .render_frame_to_image(&UiFrame::new(), Color([1.0, 0.0, 0.0, 1.0]))
            .unwrap();
        <[u8; 4]>::try_from(&out.pixels[..4]).unwrap()
    };
    // Half of the light is 188 of 255 as it is stored.
    let got = red(&mut r);
    assert!(
        got[0] == 255 && got[1].abs_diff(188) <= 1 && got[2] == 0,
        "{got:?}"
    );
    r.set_color_correction(None);
    assert_eq!(red(&mut r), [255, 0, 0, 255]);
    r.set_color_correction(Some([[f32::NAN; 3]; 3]));
    assert_eq!(red(&mut r), [255, 0, 0, 255], "nonsense is no correction");
}

#[test]
fn the_ramp_leaves_the_shipped_values_alone_and_brightens_with_a_higher_gamma() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let plain: Vec<[u8; 4]> = (0..3).map(|i| grey_at(&mut r, i)).collect();
    assert!(plain[1][0].abs_diff(128) <= 1, "{:?}", plain[1]);

    // The shipped ramp, set explicitly, is the same picture.
    r.set_gamma_ramp(GammaRamp::default());
    assert_eq!(
        (0..3).map(|i| grey_at(&mut r, i)).collect::<Vec<_>>(),
        plain
    );

    let ramp = GammaRamp {
        gamma: 1.4,
        ..GammaRamp::default()
    };
    r.set_gamma_ramp(ramp);
    for (i, grey) in [0.2f32, 0.5, 0.8].into_iter().enumerate() {
        let got = grey_at(&mut r, i as u32);
        let want = (ramp.map(0, f32::from(plain[i][0]) / 255.0) * 255.0).round() as i32;
        assert!(
            (i32::from(got[0]) - want).abs() <= 1,
            "grey {grey}: {got:?}, the table says {want}"
        );
        assert!(got[0] > plain[i][0], "a higher gamma is brighter");
        assert_eq!(got[3], 255);
    }
    // Back to the shipped values: the plain picture again.
    r.set_gamma_ramp(GammaRamp::default());
    assert_eq!(
        (0..3).map(|i| grey_at(&mut r, i)).collect::<Vec<_>>(),
        plain
    );
}
