//! Tests of the fluid boxes and the breath (`docs/re/puppet-legged-diving.md` test vectors).

use super::*;

const STEP: f32 = 1.0 / 30.0;

/// Seconds of the dive (from its start) at which `pick` fired, staying under for `seconds`.
fn fired(period: f32, health: f32, seconds: f32, pick: impl Fn(&BreathEvents) -> bool) -> Vec<f32> {
    let mut breath = Breath::default();
    assert!(breath.step(1.0, STEP, period, health).dived);
    let mut out = Vec::new();
    for i in 1..=(seconds / STEP).round() as usize {
        let events = breath.step(1.0, STEP, period, health);
        if pick(&events) {
            out.push((i as f32 * STEP * 10.0).round() / 10.0);
        }
    }
    out
}

#[test]
fn bubbles_warnings_and_drowning_come_when_the_spec_says() {
    assert_eq!(
        fired(5.0, 100.0, 12.0, |e| e.bubbles),
        [3.0, 6.0, 9.0, 12.0]
    );
    assert_eq!(
        fired(5.0, 100.0, 12.0, |e| e.warning),
        [4.0, 6.0, 8.0, 10.0, 12.0]
    );
    assert_eq!(
        fired(5.0, 100.0, 12.0, |e| e.drowning.is_some()),
        [6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0]
    );
    // The player: a warning from 40 s, damage from 61 s, ten a second.
    let warnings = fired(PLAYER_BREATH_SECONDS, 100.0, 62.5, |e| e.warning);
    assert_eq!(warnings.first(), Some(&40.0));
    let hits = fired(PLAYER_BREATH_SECONDS, 100.0, 62.5, |e| e.drowning.is_some());
    assert_eq!(hits, [61.0, 62.0]);
}

#[test]
fn drowning_takes_a_tenth_of_the_nominal_health() {
    for (health, hit) in [
        (100.0, Some(10.0)),
        (96.0, Some(9.0)),
        (5000.0, Some(500.0)),
        (9.0, None),
    ] {
        let mut breath = Breath::default();
        breath.step(1.0, STEP, 5.0, health);
        let mut got = None;
        for _ in 0..(6.5 / STEP) as usize {
            if let Some(amount) = breath.step(1.0, STEP, 5.0, health).drowning {
                got = Some(amount);
            }
        }
        assert_eq!(got, hit, "{health}");
    }
}

#[test]
fn surfacing_inhales_by_how_much_breath_was_used() {
    for (under, inhale) in [
        (0.5, Inhale::Easy),
        (1.5, Inhale::Medium),
        (4.5, Inhale::Hard),
    ] {
        let mut breath = Breath::default();
        breath.step(1.0, STEP, 5.0, 100.0);
        for _ in 0..(under / STEP).round() as usize {
            breath.step(1.0, STEP, 5.0, 100.0);
        }
        assert!(breath.is_under());
        let out = breath.step(0.6, STEP, 5.0, 100.0);
        assert_eq!(out.surfaced, Some(inhale), "{under}");
        assert!(!breath.is_under());
    }
    assert_eq!(Inhale::of(0.19), Inhale::Easy);
    assert_eq!(Inhale::of(0.2), Inhale::Medium);
    assert_eq!(Inhale::of(0.8), Inhale::Hard);
}

#[test]
fn the_dive_starts_and_ends_at_the_spec_s_thresholds() {
    let mut breath = Breath::default();
    breath.step(0.98, STEP, 5.0, 100.0);
    assert!(breath.step(0.995, STEP, 5.0, 100.0).dived);
    assert_eq!(breath.step(0.99, STEP, 5.0, 100.0).surfaced, None);
    assert!(breath.step(0.989, STEP, 5.0, 100.0).surfaced.is_some());
}

#[test]
fn a_box_gives_its_top_and_bottom_over_a_point_inside_its_sides() {
    let fluid = Fluid {
        min: Vec3::new(-10.0, -1.0, -5.0),
        max: Vec3::new(10.0, 1.0, 5.0),
        density: 1000.0,
        damping: 0.85,
    };
    let placement = Mat4::from_translation(Vec3::new(100.0, 20.0, 0.0));
    let c = fluid
        .column_at(placement, Vec3::new(105.0, 50.0, 2.0))
        .unwrap();
    assert_eq!((c.surface, c.bottom, c.density), (21.0, 19.0, 1000.0));
    assert!(
        fluid
            .column_at(placement, Vec3::new(115.0, 20.0, 0.0))
            .is_none()
    );
    // Of two, the body is in the one that reaches it with the highest surface.
    let low = FluidColumn {
        surface: 0.0,
        bottom: -4.0,
        density: 1000.0,
    };
    let far = FluidColumn {
        surface: 50.0,
        bottom: 40.0,
        density: 1000.0,
    };
    assert_eq!(deepest([low, far], -1.0, 2.2), Some(low));
    assert_eq!(deepest([low, far], 5.0, 2.2), None);
}

#[test]
fn the_air_bar_comes_up_half_way_through_the_breath_and_empties_by_the_drowning() {
    let mut breath = Breath::default();
    let period = 20.0;
    assert_eq!(breath.air_bar(period), None);
    breath.step(1.0, 0.0, period, 100.0);
    let mut after = |seconds: f32| {
        breath.step(1.0, seconds, period, 100.0);
        breath.air_bar(period)
    };
    assert_eq!(after(9.0), None);
    assert_eq!(after(1.0), Some(1.0));
    assert_eq!(after(5.0), Some(0.5));
    assert_eq!(after(5.0), Some(0.0));
    assert_eq!(after(5.0), Some(0.0), "drowning: still shown, empty");
    breath.step(0.0, 0.1, period, 100.0);
    assert_eq!(breath.air_bar(period), None, "up again");
}

#[test]
fn a_step_in_water_splashes_up_to_sixty_percent_in_and_is_silent_deeper() {
    let at = |ratio| {
        Some(Wading {
            surface: 3.0,
            ratio,
        })
    };
    assert_eq!(step_in(None), StepIn::Ground);
    assert_eq!(step_in(at(0.0)), StepIn::Ground);
    assert_eq!(step_in(at(WADE_FROM)), StepIn::Ground);
    assert_eq!(step_in(at(0.3)), StepIn::Splash(3.0));
    assert_eq!(step_in(at(WADE_UP_TO)), StepIn::Splash(3.0));
    assert_eq!(step_in(at(0.9)), StepIn::Silent);
}

#[test]
fn a_prop_splashes_when_it_goes_in_and_again_only_after_a_quarter_second_out() {
    // Never in water: a long time since.
    let mut idle = 10.0;
    assert!(!splash_due(&mut idle, false, 0.1));
    // The first touch splashes, the ones that follow every tick do not.
    assert!(splash_due(&mut idle, true, 0.1));
    for _ in 0..30 {
        assert!(!splash_due(&mut idle, true, 0.1));
    }
    // Out for 0.2 s and back: the same entry.
    for _ in 0..4 {
        assert!(!splash_due(&mut idle, false, 0.05));
    }
    assert!(!splash_due(&mut idle, true, 0.05));
    // Out for half a second: a new one.
    for _ in 0..10 {
        assert!(!splash_due(&mut idle, false, 0.05));
    }
    assert!(splash_due(&mut idle, true, 0.05));
}

#[test]
fn a_splash_grows_with_the_prop() {
    assert_eq!(splash_stretch(0.0), 1.0);
    assert!((splash_stretch(2.0) - 1.1).abs() < 1e-6);
    assert!(splash_stretch(4.0) > splash_stretch(2.0));
}

#[test]
fn water_lifts_what_is_lighter_than_it() {
    // A body of the density of water, half under, is held up by half its weight.
    assert!((lift_in(1000.0, 0.5, 1000.0) - 0.5).abs() < 1e-6);
    // Wood (500) all under is lifted twice its weight; stone (2500) two fifths.
    assert!((lift_in(1000.0, 1.0, 500.0) - 2.0).abs() < 1e-6);
    assert!((lift_in(1000.0, 1.0, 2500.0) - 0.4).abs() < 1e-6);
    // Dry, or of no known density: nothing.
    assert_eq!(lift_in(1000.0, 0.0, 500.0), 0.0);
    assert_eq!(lift_in(1000.0, 1.0, 0.0), 0.0);
}

fn pool(surface: f32, damping: f32) -> Fluid {
    Fluid {
        min: Vec3::new(-10.0, -10.0, -10.0),
        max: Vec3::new(10.0, surface, 10.0),
        density: 1000.0,
        damping,
    }
}

#[test]
fn a_ball_is_in_the_water_by_the_share_of_its_volume() {
    let water = pool(0.0, 1.25);
    let at = |y: f32| ball_in([(&water, Mat4::IDENTITY)], Vec3::new(0.0, y, 0.0), 0.5);
    assert_eq!(at(0.6), None);
    assert!((at(0.0).unwrap().ratio - 0.5).abs() < 1e-6);
    // Its lowest quarter of a diameter: 5/32 of the volume.
    assert!((at(0.25).unwrap().ratio - 0.15625).abs() < 1e-6);
    let under = at(-2.0).unwrap();
    assert_eq!(
        (under.ratio, under.density, under.damping),
        (1.0, 1000.0, 1.25)
    );
}

#[test]
fn a_fluid_takes_speed_exponentially() {
    assert!((damping_over(0.85, 1.0) - (-0.85_f32).exp()).abs() < 1e-6);
    assert!(
        (damping_over(1.25, 0.5) * damping_over(1.25, 0.5) - damping_over(1.25, 1.0)).abs() < 1e-6
    );
    assert_eq!(damping_over(0.0, 1.0), 1.0);
    assert_eq!(damping_over(-1.0, 1.0), 1.0);
}
