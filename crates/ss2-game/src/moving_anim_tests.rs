use ss2_core::math::Vec3;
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
        no_body: false,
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
        bodies: Vec::new(),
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
    // T09-190: and it has a fall for a hit from the front and from behind.
    for d in [direction::BACKWARD, direction::FORWARD] {
        let fall = death_clip(&clips, &selector(d, speed::FAST), 1);
        println!("{model}: falls {fall:?}");
        assert!(fall.is_some_and(|(_, seconds)| seconds > 0.0));
    }
}

#[test]
fn the_fall_is_named_after_the_side_the_blow_came_from() {
    // The body faces -Z: a push along +Z comes from the front and throws it on its back.
    assert_eq!(fall_direction(Vec3::ZERO, 0.0), direction::FORWARD);
    assert_eq!(fall_direction(Vec3::Z, 0.0), direction::FORWARD);
    assert_eq!(fall_direction(Vec3::NEG_Z, 0.0), direction::BACKWARD);
    assert_eq!(fall_direction(Vec3::X, 0.0), direction::LEFT);
    assert_eq!(fall_direction(Vec3::NEG_X, 0.0), direction::RIGHT);
    assert_eq!(fall_direction(Vec3::NEG_Y, 0.0), direction::UP);
}

fn fall(id: &str, towards: i32) -> PoseTransition {
    PoseTransition {
        animation: id.into(),
        reverse: false,
        from: ANY,
        to: pose::KNOCKED_OUT,
        direction: towards,
        speed: ANY,
        tools: Vec::new(),
        readiness: ANY,
        shield: -1,
        emotion: ANY,
    }
}

#[test]
fn a_dead_puppet_takes_the_fall_of_its_direction() {
    let mut chain = biped();
    chain[0].transitions = vec![
        fall("Knockdown_Front", direction::FORWARD),
        fall("Knockdown_Back", direction::BACKWARD),
    ];
    let clips = ModelClips::with_clips([
        ("Knockdown_Front".to_string(), 1.5),
        ("Knockdown_Back".to_string(), 2.0),
    ])
    .with_moving_schemes(chain);
    let wanted = selector(direction::BACKWARD, speed::FAST);
    assert_eq!(
        death_clip(&clips, &wanted, 7),
        Some(("Knockdown_Back".to_string(), 2.0))
    );
    let sideways = selector(direction::LEFT, speed::FAST);
    assert_eq!(death_clip(&clips, &sideways, 7), None);
}

fn arms(id: &str, tools: &[&str], pose: i32, readiness: i32) -> ss2_format_mat::BodyOverride {
    ss2_format_mat::BodyOverride {
        animation: id.into(),
        tools: tools.iter().map(|t| (*t).to_string()).collect(),
        pose,
        readiness,
        shield: -1,
        emotion: ANY,
    }
}

fn holding(tools: &[&str], readiness: i32) -> Selector {
    Selector {
        pose: pose::STAND,
        direction: direction::NOT_MOVING,
        speed: speed::IDLE,
        readiness,
        shield: -1,
        emotion: 0,
        tools: tools.iter().map(|t| (*t).to_string()).collect(),
    }
}

#[test]
fn the_body_override_takes_the_best_tool_fit_and_never_a_missing_tool() {
    let mut chain = biped();
    chain[0].bodies = vec![
        arms("Body_Gun", &["Gun"], ANY, ANY),
        arms("Body_Any", &["<Any>"], ANY, ANY),
        arms("Body_Swim", &["Gun"], pose::SWIM, ANY),
    ];
    let idle = &chain[0].animations[1];
    let wanted = holding(&["Gun"], 1);
    let best = choose_body(&chain, &wanted, idle).map(|b| b.animation.as_str());
    assert_eq!(best, Some("Body_Gun"));
    // Another tool: only `<Any>` fits.
    let other = holding(&["Club"], 1);
    let best = choose_body(&chain, &other, idle).map(|b| b.animation.as_str());
    assert_eq!(best, Some("Body_Any"));
    // Nothing held: every record asks for a tool, none is taken.
    assert_eq!(choose_body(&chain, &holding(&[], 1), idle), None);
}

#[test]
fn an_exact_or_forbidding_all_record_takes_no_override() {
    let mut chain = biped();
    chain[0].bodies = vec![arms("Body_Gun", &["Gun"], ANY, ANY)];
    let mut run = chain[0].animations[2].clone();
    run.tools = vec!["Gun".into()];
    run.readiness = 1;
    run.emotion = 0;
    // Every tool named, readiness, shield and emotion equal: the record fits exactly.
    assert_eq!(choose_body(&chain, &holding(&["Gun"], 1), &run), None);
    // Readiness differs: the override is looked for.
    assert!(choose_body(&chain, &holding(&["Gun"], 0), &run).is_some());
    run.no_body = true;
    assert_eq!(choose_body(&chain, &holding(&["Gun"], 0), &run), None);
}

/// A walk that asks for the tools held beats the plain one and forbids the override; the idle,
/// which names no tool, plays with the override of the tools over it.
#[test]
fn a_held_tool_picks_its_walk_and_lays_its_override_over_the_idle() {
    let mut chain = biped();
    let mut armed = record("Walk_Club", 1.41, ANY, speed::SLOW);
    armed.tools = vec!["Club".into()];
    armed.no_body = true;
    chain[0].animations.push(armed);
    chain[0].bodies = vec![arms("Body_Club", &["Club"], ANY, ANY)];
    let clips = ModelClips::with_clips(
        ["Idle", "Walk", "Walk_Club", "Body_Club"].map(|n| (n.to_string(), 1.0)),
    )
    .with_moving_schemes(chain);
    let playing = |state: &Locomotion| state.playing().map(|p| p.clip.clone());
    let body = |state: &Locomotion| state.body().map(|(clip, at)| (clip.to_string(), at));

    // Empty hands: the plain walk, nothing over it.
    let mut state = Locomotion::default();
    let empty = holding(&[], 0);
    let mut walking = empty.clone();
    walking.direction = direction::FORWARD;
    state.update(&clips, walking, step(1.0, 0.1), 0);
    assert_eq!(playing(&state).as_deref(), Some("Walk"));
    assert_eq!(body(&state), None);

    // With the club: its own walk.
    let mut armed = holding(&["Club"], 0);
    armed.direction = direction::FORWARD;
    state.update(&clips, armed, step(1.0, 0.1), 0);
    assert_eq!(playing(&state).as_deref(), Some("Walk_Club"));
    assert_eq!(body(&state), None);

    // Standing: the idle with the club's override, running at its own speed.
    let standing = holding(&["Club"], 0);
    state.update(&clips, standing.clone(), step(0.0, 0.1), 0);
    assert_eq!(playing(&state).as_deref(), Some("Idle"));
    assert_eq!(body(&state), Some(("Body_Club".into(), 0.0)));
    state.update(&clips, standing, step(0.0, 0.25), 0);
    assert_eq!(body(&state), Some(("Body_Club".into(), 0.25)));

    // The club gone: the override goes and the idle starts over.
    let changes = state.changes();
    state.update(&clips, empty, step(0.0, 0.1), 0);
    assert_eq!(body(&state), None);
    assert_eq!(state.changes(), changes + 1);
}

fn change(from: i32, to: i32, id: &str, reverse: bool) -> PoseTransition {
    PoseTransition {
        animation: id.into(),
        reverse,
        from,
        to,
        direction: ANY,
        speed: ANY,
        tools: Vec::new(),
        readiness: ANY,
        shield: -1,
        emotion: ANY,
    }
}

#[test]
fn a_change_between_stand_and_crouch_plays_its_clip_first_and_waits_for_it() {
    let mut chain = biped();
    chain[0].transitions = vec![
        change(pose::STAND, pose::CROUCH, "Crouch", false),
        change(pose::CROUCH, pose::STAND, "Crouch", true),
    ];
    let clips = ModelClips::with_clips(
        [("Idle", 1.0), ("Walk", 1.0), ("Crouch", 1.0)].map(|(n, s)| (n.to_string(), s)),
    )
    .with_moving_schemes(chain);
    let mut state = Locomotion::default();
    let stand = selector(direction::NOT_MOVING, speed::IDLE);
    let crouch = Selector {
        pose: pose::CROUCH,
        ..stand.clone()
    };
    // Standing: the pose is only noted.
    assert!(!state.follow_pose(&clips, &stand, step(0.0, 0.1), 1));
    state.update(&clips, stand.clone(), step(0.0, 0.1), 1);
    assert_eq!(state.playing().unwrap().clip, "Idle");
    // The crouch: the clip plays for its length less 0.2 s (0.8 s), forward.
    let mut held = 0.0_f32;
    while state.follow_pose(&clips, &crouch, step(0.0, 0.1), 1) {
        assert_eq!(state.playing().unwrap().clip, "Crouch");
        held += 0.1;
        assert!(held < 1.0);
    }
    assert!((held - 0.7).abs() < 0.11, "{held}");
    assert!(
        state.playing().is_none(),
        "the moving animation is chosen next"
    );
    // Up again: the same clip, backwards.
    assert!(state.follow_pose(&clips, &stand, step(0.0, 0.1), 1));
    let playing = state.playing().unwrap();
    assert_eq!(playing.clip, "Crouch");
    assert!(playing.time() > 0.8, "{}", playing.time());
}

#[test]
fn a_pose_without_a_change_clip_or_a_model_without_the_clip_changes_at_once() {
    let clips = clips();
    let mut state = Locomotion::default();
    let stand = selector(direction::NOT_MOVING, speed::IDLE);
    let crouch = Selector {
        pose: pose::CROUCH,
        ..stand.clone()
    };
    assert!(!state.follow_pose(&clips, &stand, step(0.0, 0.1), 1));
    assert!(!state.follow_pose(&clips, &crouch, step(0.0, 0.1), 1));
}

#[test]
fn a_puppet_in_the_air_takes_the_fall_clip_and_the_landing_plays_its_change_clip() {
    let mut chain = biped();
    let mut falling = record("FallLoop", -1.0, ANY, ANY);
    falling.pose = pose::FALL;
    chain[0].animations.push(falling);
    chain[0].transitions = vec![
        change(pose::STAND, pose::FALL, "Jump", false),
        change(pose::FALL, pose::STAND, "Land", false),
    ];
    let clips = ModelClips::with_clips(
        [
            ("Idle", 1.0),
            ("Run", 1.0),
            ("FallLoop", 1.0),
            ("Jump", 1.0),
            ("Land", 1.0),
        ]
        .map(|(n, s)| (n.to_string(), s)),
    )
    .with_moving_schemes(chain);
    let mut state = Locomotion::default();
    let run = selector(direction::FORWARD, speed::FAST);
    let air = Selector {
        pose: pose::FALL,
        ..run.clone()
    };
    assert!(!state.follow_pose(&clips, &run, step(8.0, 0.1), 1));
    state.update(&clips, run.clone(), step(8.0, 0.1), 1);
    assert_eq!(state.playing().unwrap().clip, "Run");
    // The edge: the take-off clip, then the fall clip, not the run.
    let mut guard = 0;
    while state.follow_pose(&clips, &air, step(8.0, 0.1), 1) {
        assert_eq!(state.playing().unwrap().clip, "Jump");
        guard += 1;
        assert!(guard < 20);
    }
    state.update(&clips, air.clone(), step(8.0, 0.1), 1);
    assert_eq!(state.playing().unwrap().clip, "FallLoop");
    // The floor: the landing clip.
    assert!(state.follow_pose(&clips, &run, step(8.0, 0.1), 1));
    assert_eq!(state.playing().unwrap().clip, "Land");
}

#[test]
fn a_model_without_a_fall_record_keeps_moving_in_the_air() {
    let chain = biped();
    let air = Selector {
        pose: pose::FALL,
        ..selector(direction::FORWARD, speed::FAST)
    };
    // The stand records still answer: nothing is left without a clip.
    assert_eq!(
        choose(&chain, &air).map(|r| r.animation.as_str()),
        Some("Run")
    );
}
