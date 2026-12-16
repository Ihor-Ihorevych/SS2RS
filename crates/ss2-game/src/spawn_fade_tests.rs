use super::*;

#[test]
fn the_view_starts_black_and_clears_over_half_a_second() {
    assert_eq!(color_at(0.0), Some([0.0, 0.0, 0.0, 1.0]));
    let quarter = color_at(0.25).expect("still fading");
    assert!((quarter[3] - 0.5).abs() < 0.01, "{quarter:?}");
    assert_eq!(&quarter[..3], &[0.0, 0.0, 0.0]);
    let late = color_at(0.49).expect("still fading");
    assert!(late[3] < 0.05, "{late:?}");
}

#[test]
fn the_alpha_falls_steadily() {
    let mut last = 1.0_f32;
    for i in 0..49 {
        let alpha = color_at(i as f32 * 0.01).expect("fading")[3];
        assert!(alpha <= last, "at {i}: {alpha} after {last}");
        last = alpha;
    }
}

#[test]
fn there_is_no_fade_outside_its_half_second() {
    assert_eq!(color_at(FADE_SECONDS), None);
    assert_eq!(color_at(3.0), None);
    assert_eq!(color_at(-0.1), None);
    assert_eq!(color_at(f32::NAN), None);
    assert_eq!(color_at(f32::INFINITY), None);
}

#[test]
fn the_alpha_is_a_whole_number_of_256ths() {
    for i in 0..49 {
        let alpha = color_at(i as f32 * 0.01).expect("fading")[3] * 255.0;
        assert!((alpha - alpha.round()).abs() < 1e-3, "{alpha}");
    }
}
