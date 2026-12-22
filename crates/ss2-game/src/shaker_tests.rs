use super::*;

fn thunder() -> Shaker {
    // The two thunder secrets of `1_7`.
    Shaker::new(ShakingParams {
        hot_spot: 5.0,
        fall_off: 30.0,
        damping: 1.0,
        y_intensity: 0.01,
        z_intensity: 0.01,
        b_intensity: 1.0,
        y_freq: 9.0,
        z_freq: 8.0,
        b_freq: 10.0,
        const_period: 0.0,
    })
}

#[test]
fn a_shaker_nobody_started_is_silent() {
    let shaker = thunder();
    assert_eq!(shaker.strength(3.0, 1.0), 0.0);
    assert!(shaker.view_shake(3.0, 1.0).is_still());
}

#[test]
fn the_strength_is_full_in_the_hot_spot_and_falls_in_a_line_to_the_fall_off() {
    let mut shaker = thunder();
    shaker.start(10.0);
    assert_eq!(shaker.strength(10.0, 0.0), 1.0);
    assert_eq!(shaker.strength(10.0, 5.0), 1.0);
    // Halfway between 5 and 30.
    assert!((shaker.strength(10.0, 17.5) - 0.5).abs() < 1.0e-6);
    assert_eq!(shaker.strength(10.0, 30.0), 0.0);
    assert_eq!(shaker.strength(10.0, 300.0), 0.0);
}

#[test]
fn the_shake_decays_by_the_damping_after_the_held_period() {
    let mut shaker = thunder();
    shaker.params.damping = 2.0;
    shaker.start(0.0);
    // No hold: exp(-2 t).
    assert!((shaker.strength(1.0, 0.0) - (-2.0f32).exp()).abs() < 1.0e-6);
    shaker.params.const_period = 5.0;
    assert_eq!(shaker.strength(4.9, 0.0), 1.0);
    assert!((shaker.strength(6.0, 0.0) - (-2.0f32).exp()).abs() < 1.0e-6);
}

#[test]
fn it_shakes_by_the_sines_of_its_intensities() {
    let mut shaker = thunder();
    shaker.start(0.0);
    // A quarter of the up shake's period: the sine is at its top, the decay is exp(-t).
    let t = 0.25 / 9.0;
    let shake = shaker.view_shake(t, 0.0);
    let decay = (-t).exp() as f32;
    assert!((shake.up - 0.01 * decay).abs() < 1.0e-6);
    // The other two are at other phases but never past their intensity.
    assert!(shake.forward.abs() <= 0.01);
    assert!(shake.roll.abs() <= 1.0f32.to_radians());
}

#[test]
fn bank_is_in_degrees() {
    let mut shaker = Shaker::new(ShakingParams {
        y_intensity: 0.0,
        z_intensity: 0.0,
        b_intensity: 4.0,
        b_freq: 1.0,
        damping: 0.0,
        ..ShakingParams::default()
    });
    shaker.start(0.0);
    let shake = shaker.view_shake(0.25, 0.0);
    assert!((shake.roll - 4.0f32.to_radians()).abs() < 1.0e-6);
}

#[test]
fn starting_again_begins_afresh_and_stopping_ends_it() {
    let mut shaker = thunder();
    shaker.start(0.0);
    let late = shaker.strength(8.0, 0.0);
    shaker.start(8.0);
    assert!(shaker.strength(8.0, 0.0) > late);
    shaker.stop();
    assert_eq!(shaker.strength(8.1, 0.0), 0.0);
}

#[test]
fn shakes_add_up() {
    let a = ViewShake {
        up: 0.1,
        forward: 0.2,
        roll: 0.3,
    };
    let mut sum = a;
    sum += a;
    assert_eq!(
        sum,
        ViewShake {
            up: 0.2,
            forward: 0.4,
            roll: 0.6
        }
    );
}

#[test]
fn reduced_motion_keeps_the_view_still() {
    let shake = ViewShake {
        up: 0.1,
        forward: -0.2,
        roll: 0.3,
    };
    assert_eq!(shake.scaled(1.0), shake);
    assert!(shake.scaled(0.0).is_still());
}
