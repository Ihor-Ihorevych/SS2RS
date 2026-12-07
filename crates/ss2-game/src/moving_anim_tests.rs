use ss2_format_mat::SchemeRef;

use super::*;

const ANY: i32 = MOVING_ANY;

fn record(id: &str, nominal: f32, direction: i32, speed: i32) -> MovingAnimation {
    MovingAnimation {
        animation: id.into(),
        term: false,
        nominal,
        reverse: false,
        pose: pose::STAND,
        direction,
        speed,
        tools: Vec::new(),
        readiness: ANY,
        shield: -1,
        emotion: ANY,
    }
}

/// The standing part of the bipeds' scheme.
fn biped() -> Vec<MovingAnimationScheme> {
    vec![MovingAnimationScheme {
        animations: vec![
            record("BackPedalRun", 6.2, direction::BACKWARD, speed::FAST),
            record("Idle", -1.0, direction::NOT_MOVING, speed::IDLE),
            record("Run", 6.416, ANY, speed::FAST),
            record("StrafeRunLeft", 4.5, direction::LEFT, speed::FAST),
            record("StrafeRunRight", 4.5, direction::RIGHT, speed::FAST),
            record("TurnLeft", -1.0, direction::TURN_LEFT, speed::IDLE),
            record("Walk", 2.017, ANY, speed::SLOW),
        ],
        transitions: Vec::new(),
        base: SchemeRef::None,
    }]
}

fn selector(direction: i32, speed: i32) -> Selector {
    Selector {
        pose: pose::STAND,
        direction,
        speed,
        readiness: 1,
        shield: 0,
        emotion: 1,
        tools: Vec::new(),
    }
}

fn clips() -> ModelClips {
    ModelClips::with_clips(
        [
            "BackPedalRun",
            "Idle",
            "Run",
            "StrafeRunLeft",
            "StrafeRunRight",
            "TurnLeft",
            "Walk",
        ]
        .map(|n| (n.to_string(), 1.0)),
    )
    .with_moving_schemes(biped())
}

#[test]
fn the_direction_and_speed_choose_the_animation() {
    let chain = biped();
    let name = |d, s| choose(&chain, &selector(d, s)).map(|r| r.animation.as_str());
    assert_eq!(name(direction::FORWARD, speed::FAST), Some("Run"));
    assert_eq!(name(direction::FORWARD, speed::SLOW), Some("Walk"));
    assert_eq!(name(direction::BACKWARD, speed::FAST), Some("BackPedalRun"));
    assert_eq!(name(direction::LEFT, speed::FAST), Some("StrafeRunLeft"));
    assert_eq!(name(direction::RIGHT, speed::FAST), Some("StrafeRunRight"));
    assert_eq!(name(direction::NOT_MOVING, speed::IDLE), Some("Idle"));
    assert_eq!(name(direction::TURN_LEFT, speed::IDLE), Some("TurnLeft"));
}

#[test]
fn the_quadrant_and_the_turn_name_the_direction() {
    assert_eq!(walking_direction(1), direction::LEFT);
    assert_eq!(walking_direction(-1), direction::RIGHT);
    assert_eq!(walking_direction(2), direction::BACKWARD);
    assert_eq!(standing_direction(1.0), direction::TURN_LEFT);
    assert_eq!(standing_direction(-1.0), direction::TURN_RIGHT);
    assert_eq!(standing_direction(0.0), direction::NOT_MOVING);
}

fn step(speed: f32, dt: f32) -> Step {
    Step {
        speed,
        slow_limit: DEFAULT_SLOW_LIMIT,
        stretch: 1.0,
        dt,
    }
}

#[test]
fn the_clip_plays_at_the_speed_over_the_ground_at_any_frame_rate() {
    let clips = clips();
    // Half the run's nominal speed, for one second, in 144 and in 20 steps.
    for rate in [144u16, 20] {
        let mut state = Locomotion::default();
        let dt = 1.0 / f32::from(rate);
        for _ in 0..=rate / 2 {
            state.update(&clips, selector(direction::FORWARD, 0), step(3.208, dt), 1);
        }
        let playing = state.playing().unwrap();
        assert_eq!(playing.clip, "Run");
        assert!((playing.rate - 0.5).abs() < 1e-3, "{}", playing.rate);
        assert!((playing.time() - 0.25).abs() < 1e-3, "{}", playing.time());
        assert_eq!(state.changes(), 1);
    }
}

#[test]
fn a_small_change_of_speed_keeps_the_class_and_a_turn_to_the_side_changes_the_clip() {
    let clips = clips();
    let mut state = Locomotion::default();
    state.update(&clips, selector(direction::FORWARD, 0), step(2.6, 0.01), 1);
    assert_eq!(state.playing().unwrap().clip, "Run");
    state.update(&clips, selector(direction::FORWARD, 0), step(2.4, 0.01), 1);
    assert_eq!(state.playing().unwrap().clip, "Run");
    state.update(&clips, selector(direction::LEFT, 0), step(4.5, 0.01), 1);
    assert_eq!(state.playing().unwrap().clip, "StrafeRunLeft");
    state.update(
        &clips,
        selector(direction::NOT_MOVING, 0),
        step(0.0, 0.01),
        1,
    );
    assert_eq!(state.playing().unwrap().clip, "Idle");
}

/// Data-gated: the Barbarian's model has a moving scheme whose strafe and backpedal choices are
/// clips it has. Skips without `SS2_DATA_DIR`.
#[test]
fn a_retail_biped_strafes_and_backpedals() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let model = crate::model_clips::puppet_model_path(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Enemies/Barbarian.ep",
    )
    .unwrap();
    let clips = ModelClips::load(&vfs, &model).unwrap();
    let mut shown = Vec::new();
    for d in [
        direction::FORWARD,
        direction::LEFT,
        direction::RIGHT,
        direction::BACKWARD,
    ] {
        let mut state = Locomotion::default();
        state.update(&clips, selector(d, 0), step(5.0, 0.01), 1);
        shown.push(state.playing().expect("a clip").clip.clone());
    }
    println!("{model}: {shown:?}");
    for (i, a) in shown.iter().enumerate() {
        assert!(shown[i + 1..].iter().all(|b| a != b), "{shown:?}");
    }
}
