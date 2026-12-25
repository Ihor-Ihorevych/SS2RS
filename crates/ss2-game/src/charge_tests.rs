use super::*;

/// A fixed draw.
struct Half;

impl UnitRng for Half {
    fn next_unit(&mut self) -> f32 {
        0.5
    }
}

/// A foe `distance` metres ahead (-Z) of a puppet at the origin that faces it.
fn ctx(distance: f32) -> ExecContext {
    ExecContext {
        forward: Vec3::NEG_Z,
        foe_direction: Some(Vec3::NEG_Z),
        foe_point: Some(Vec3::new(0.0, 0.0, -distance)),
        horizontal_distance: Some(distance),
        foe_angle_deg: Some(0.0),
        foe_visible: true,
        nominal_speed: 4.0,
        ..ExecContext::default()
    }
}

const DT: f32 = 0.1;

fn leap() -> LeapRecord {
    LeapRecord {
        animation: "empty".to_string(),
        forward: 1.5,
        up: 0.5,
        damage: 20.0,
        damage_type: DamageType::Punch,
        kick_impulse: 1500.0,
        launch_heading: 0.0,
        launch_pitch: 20.0,
        run_away: 0.5,
        wait_after: 0.0,
        rotate: false,
        after_animation: String::new(),
        after_probability: 0.0,
    }
}

#[test]
fn a_leap_jumps_by_the_records_tempo_hits_once_and_runs_on_when_it_missed() {
    let mut at = ctx(6.0);
    let mut run = LeapRun::start(&leap(), &at).unwrap();
    let first = run.advance(DT, &at, None, &mut Half);
    let Movement::Leap { by, up: Some(up) } = first.movement else {
        panic!("{first:?}");
    };
    // 1.5 x 4 m/s forward, 0.5 x 4 m/s up.
    assert!((by.z + 0.6).abs() < 1e-5 && (up - 2.0).abs() < 1e-5);
    at.airborne = true;
    at.foe_touching = true;
    assert_eq!(run.advance(DT, &at, None, &mut Half).fires.len(), 1);
    assert!(run.advance(DT, &at, None, &mut Half).fires.is_empty());

    // A miss: on landing it runs on forward, then the behaviour ends.
    let mut at = ctx(6.0);
    let mut run = LeapRun::start(&leap(), &at).unwrap();
    let mut ran = 0.0;
    let mut ended = false;
    for tick in 0..60 {
        at.airborne = tick < 8;
        let step = run.advance(DT, &at, None, &mut Half);
        if let Movement::Step { by, .. } = step.movement {
            ran -= by.z;
        }
        if step.done {
            ended = true;
            break;
        }
    }
    // 0.5 s at 4 m/s (a tick more or less).
    assert!(ended && (1.5..2.5).contains(&ran), "{ran}");
}

/// T09-822: the kleer's 0.5 s wait after its leap is waited twice.
#[test]
fn a_leap_is_refused_when_the_foe_cannot_be_seen() {
    let hidden = ExecContext {
        foe_visible: false,
        ..ctx(6.0)
    };
    assert!(LeapRun::start(&leap(), &hidden).is_none());
}

#[test]
fn a_leap_waits_the_records_wait_twice_after_it() {
    let record = LeapRecord {
        run_away: 0.0,
        wait_after: 0.5,
        ..leap()
    };
    let mut at = ctx(6.0);
    let mut run = LeapRun::start(&record, &at).unwrap();
    let mut halted = 0.0;
    for _ in 0..60 {
        let step = run.advance(DT, &at, None, &mut Half);
        if step.movement == Movement::Halt && !step.done {
            halted += DT;
        }
        at.airborne = false;
        if step.done {
            break;
        }
    }
    assert!((0.95..1.25).contains(&halted), "{halted}");
}

/// T09-849: a kung-fu zombie's leap turns to its foe before the second wait.
#[test]
fn a_turning_leap_stands_and_looks_at_its_foe_until_it_faces_it() {
    let record = LeapRecord {
        run_away: 0.0,
        wait_after: 0.2,
        rotate: true,
        ..leap()
    };
    let turning = Movement::FaceFoe;
    let mut at = ctx(6.0);
    let mut run = LeapRun::start(&record, &at).unwrap();
    at.foe_angle_deg = Some(0.0);
    let mut turned = 0;
    // Land with the foe behind it.
    for tick in 0..20 {
        if tick == 1 {
            at.foe_angle_deg = Some(150.0);
        }
        let step = run.advance(DT, &at, None, &mut Half);
        assert!(!step.done);
        turned += usize::from(step.movement == turning);
    }
    assert!(turned > 3, "{turned}");
    at.foe_angle_deg = Some(10.0);
    let mut left = 0;
    while !run.advance(DT, &at, None, &mut Half).done {
        left += 1;
        assert!(left < 10);
    }
    assert!(left >= 2, "the second wait: {left}");

    // The body turns although the foe is inside the angle it may look round (70 degrees).
    use crate::facing::{Look, TurnInput, Turning, body_cone};
    let step = Turning::default().step(&TurnInput {
        yaw: 0.0,
        dt: DT,
        want: None,
        look: Look::At(0.7),
        moving_rate: 3.0,
        standing_rate: 3.0,
        allowed_angle: 0.8,
        abilities: 0,
        cone: body_cone(turning, false, 70f32.to_radians()),
    });
    assert!(step.turned > 0.2, "{}", step.turned);
}

#[test]
fn a_run_over_approaches_fast_then_runs_on_for_its_time_and_kicks_once() {
    let record = RunOverRecord {
        speed: 2.0,
        time_min: 0.5,
        time_max: 0.5,
        run_through: 3.25,
        kick_distance: 3.0,
        post_wait: 0.2,
        kick: MeleeSwing {
            animation: "Kick".to_string(),
            blasts: Vec::new(),
        },
    };
    let mut at = ctx(10.0);
    at.melee_busy = 0.1;
    let mut run = RunOverRun::start(&record, 1, &at, &mut Half).unwrap();
    assert!(!run.charging());
    run.advance(DT, &at, None, &mut Half);
    let step = run.advance(DT, &at, None, &mut Half);
    let Movement::Step { by, .. } = step.movement else {
        panic!("{step:?}");
    };
    assert!((by.z + 0.8).abs() < 1e-5, "twice the 4 m/s: {by}");
    assert!(run.charging());
    // Close enough: it runs on, kicks, waits and ends.
    at.horizontal_distance = Some(2.0);
    at.foe_distance = Some(0.0);
    let mut hits = 0;
    let mut ticks = 0;
    loop {
        let step = run.advance(DT, &at, None, &mut Half);
        hits += step.fires.len();
        ticks += 1;
        assert!(ticks < 30);
        if step.done {
            break;
        }
    }
    assert_eq!(hits, 1);
    assert!(ticks >= 8, "{ticks}");
}

/// T09-841: the distances are 3-D ones, and the run-over ends turned to its foe again.
#[test]
fn a_run_over_measures_in_3d_and_turns_back_before_it_ends() {
    let record = RunOverRecord {
        speed: 2.0,
        time_min: 0.2,
        time_max: 0.2,
        run_through: 7.0,
        kick_distance: 3.0,
        post_wait: 0.0,
        kick: MeleeSwing {
            animation: "empty".to_string(),
            blasts: Vec::new(),
        },
    };
    // Near on the ground, 12 m away with the height: it goes on approaching.
    let mut at = ctx(5.0);
    at.foe_distance = Some(12.0);
    let mut run = RunOverRun::start(&record, 1, &at, &mut Half).unwrap();
    for _ in 0..20 {
        assert!(!run.advance(DT, &at, None, &mut Half).done);
    }
    assert!(matches!(run.stage, OverStage::Approach));
    // It gets there, runs on and ends up with the foe behind it: not over until it has turned.
    at.foe_distance = Some(5.0);
    at.foe_angle_deg = Some(180.0);
    for _ in 0..8 {
        assert!(!run.advance(DT, &at, None, &mut Half).done);
    }
    assert!(!run.charging());
    at.foe_angle_deg = Some(0.0);
    assert!(run.advance(DT, &at, None, &mut Half).done);
}

/// T09-868: a flier's run-over comes down at its foe and goes on the way it looks; a harpy passed over his head at
/// its flying height, out of its own kick's reach.
#[test]
fn a_fliers_run_over_comes_down_at_its_foe() {
    let record = RunOverRecord {
        speed: 1.5,
        time_min: 3.0,
        time_max: 3.0,
        run_through: 7.0,
        kick_distance: 0.0,
        post_wait: 1.0,
        kick: MeleeSwing {
            animation: "empty".to_string(),
            blasts: Vec::new(),
        },
    };
    let mut at = ctx(10.0);
    at.flies = true;
    at.position = Vec3::new(0.0, 6.0, 0.0);
    at.foe_distance = Some(11.7);
    let mut run = RunOverRun::start(&record, 1, &at, &mut Half).unwrap();
    let way = |run: &mut RunOverRun, at: &ExecContext| match run
        .advance(DT, at, None, &mut Half)
        .movement
    {
        Movement::Fly { to, speed } => (to, speed),
        other => panic!("{other:?}"),
    };
    assert_eq!(way(&mut run, &at), (at.foe_point.unwrap(), Some(4.0)));
    assert_eq!(way(&mut run, &at), (at.foe_point.unwrap(), Some(6.0)));
    // Near enough: on through him, the way it comes down.
    at.foe_distance = Some(6.0);
    at.look_pitch = -30.0_f32.to_radians();
    way(&mut run, &at);
    let (to, speed) = way(&mut run, &at);
    assert!((to - Vec3::new(0.0, -3.0, -15.588)).length() < 0.01, "{to}");
    assert_eq!(speed, Some(6.0));
}
