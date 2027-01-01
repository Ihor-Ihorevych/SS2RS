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
    at.touching = Some(Touch {
        by: Foe::Player(0),
        is_foe: true,
    });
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

/// How far the leap runs on after its landing, and whom it hit, when it touches `met` in the air.
fn leap_into(met: &[Touch]) -> (f32, Vec<Foe>) {
    let mut at = ctx(6.0);
    let mut run = LeapRun::start(&leap(), &at).unwrap();
    let (mut ran, mut hurt) = (0.0, Vec::new());
    for tick in 0..60 {
        at.airborne = tick < 8;
        // Before the jump nobody is hurt.
        at.touching = (tick > 1).then(|| met.get(tick - 2).copied()).flatten();
        let step = run.advance(DT, &at, None, &mut Half);
        for fire in &step.fires {
            let Fire::Touch { damage, by, blow } = fire else {
                panic!("{fire:?}");
            };
            assert!(*damage == 20.0 && blow.kick_impulse == 1500.0);
            hurt.push(*by);
        }
        if let Movement::Step { by, .. } = step.movement {
            ran -= by.z;
        }
        if step.done {
            break;
        }
    }
    (ran, hurt)
}

/// T09-884: the leap's one hit goes to the first one it touches, foe or not; it runs on after its landing unless
/// it touched its foe.
#[test]
fn a_leap_hits_the_first_one_it_touches_and_only_its_foe_stops_the_run() {
    let foe = Touch {
        by: Foe::Player(0),
        is_foe: true,
    };
    let friend = Touch {
        by: Foe::Player(1),
        is_foe: false,
    };
    let (ran, hurt) = leap_into(&[friend, friend]);
    assert_eq!(hurt, [Foe::Player(1)]);
    assert!((1.5..2.5).contains(&ran), "it runs on: {ran}");
    let (ran, hurt) = leap_into(&[friend, foe]);
    assert_eq!(hurt, [Foe::Player(1)], "the hit is spent");
    assert_eq!(ran, 0.0);
    let (ran, hurt) = leap_into(&[foe, friend]);
    assert_eq!(hurt, [Foe::Player(0)]);
    assert_eq!(ran, 0.0);
}

/// T09-884: a leap that missed still hurts whom it touches as it runs on, or who walks into it as it waits.
#[test]
fn a_leap_hurts_until_its_end() {
    let record = LeapRecord {
        run_away: 0.3,
        wait_after: 0.5,
        ..leap()
    };
    for late in [false, true] {
        let mut at = ctx(6.0);
        let mut run = LeapRun::start(&record, &at).unwrap();
        assert_eq!(run.way(), None, "it has not jumped");
        let mut hits = 0;
        for tick in 0..60 {
            at.airborne = tick < 8;
            let way = run.way();
            at.touching = way
                .filter(|w| tick > 9 && (*w == Vec3::ZERO) == late)
                .map(|_| Touch {
                    by: Foe::Player(0),
                    is_foe: true,
                });
            let step = run.advance(DT, &at, None, &mut Half);
            hits += step.fires.len();
            if step.done {
                break;
            }
        }
        assert_eq!(hits, 1, "late: {late}");
    }
}

/// T09-884: whom a leaper at the origin, carried along -Z, touches.
#[test]
fn a_leaper_touches_its_foe_first_and_nobody_at_its_side() {
    let near = |who, x: f32, y: f32, z: f32| Near {
        who,
        feet: Vec3::new(x, y, z),
        height: 1.8,
        reach: 1.0,
    };
    let (host, mate) = (Foe::Player(0), Foe::Player(1));
    let puppet = |n| Foe::Puppet(ss2_sim::EntityId::from_u64(n));
    let at = |way, near: &[Near]| {
        touched(Vec3::ZERO, 2.0, way, Some(host), near.iter().copied()).map(|t| (t.by, t.is_foe))
    };
    let flight = Vec3::NEG_Z * 6.0;
    // The foe before one that is nearer; without it the deepest.
    let (foe, other) = (near(host, 0.0, 0.0, -1.05), near(mate, 0.0, 0.0, -0.5));
    assert_eq!(at(flight, &[other, foe]), Some((host, true)));
    assert_eq!(
        at(flight, &[near(puppet(3), 0.5, 0.0, -0.9), other]),
        Some((mate, false))
    );
    // Out of reach, above its head, behind it, at its side.
    assert_eq!(at(flight, &[near(mate, 0.0, 0.0, -1.2)]), None);
    assert_eq!(at(flight, &[near(mate, 0.0, 2.1, -0.5)]), None);
    assert_eq!(at(flight, &[near(puppet(3), 0.0, 0.0, 0.8)]), None);
    assert_eq!(at(flight, &[near(puppet(3), 0.9, 0.0, 0.0)]), None);
    // As it stands a player walks into it, the pack beside it does not count.
    assert_eq!(at(Vec3::ZERO, &[other]), Some((mate, false)));
    assert_eq!(at(Vec3::ZERO, &[near(puppet(3), 0.0, 0.0, -0.8)]), None);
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
    // Close enough: it runs on, kicks and ends.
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
        // T09-947: after a kick it does not stand and wait.
        assert!(!matches!(step.movement, Movement::Halt), "tick {ticks}");
    }
    assert_eq!(hits, 1);
    assert!(ticks >= 5, "{ticks}");
}

/// T09-947: a run that came to no kick stops for the record's wait; without a run-through distance
/// it goes at where its foe was when it began.
#[test]
fn a_run_over_without_a_kick_waits_and_one_without_a_distance_keeps_its_way() {
    let record = RunOverRecord {
        speed: 2.0,
        time_min: 0.5,
        time_max: 0.5,
        run_through: -1.0,
        kick_distance: 1.0,
        post_wait: 0.3,
        kick: MeleeSwing {
            animation: "Kick".to_string(),
            blasts: Vec::new(),
        },
    };
    let mut at = ctx(10.0);
    at.foe_distance = Some(10.0);
    let mut run = RunOverRun::start(&record, 1, &at, &mut Half).unwrap();
    run.advance(DT, &at, None, &mut Half);
    run.advance(DT, &at, None, &mut Half);
    // He steps aside.
    at.foe_direction = Some(Vec3::X);
    let (mut ran, mut stood) = (0, 0);
    loop {
        let step = run.advance(DT, &at, None, &mut Half);
        if step.done {
            break;
        }
        match step.movement {
            Movement::Step { by, .. } => {
                assert!(by.x.abs() < 1e-5 && by.z < 0.0, "{by}");
                ran += 1;
            }
            Movement::Halt => stood += 1,
            other => panic!("{other:?}"),
        }
        assert!(ran + stood < 30);
    }
    assert!(ran >= 4 && stood >= 3, "{ran} {stood}");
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
