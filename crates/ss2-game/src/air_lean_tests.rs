use super::*;

const DT: f32 = 1.0 / 60.0;
const GRAVITY: f32 = 20.0;

/// The helicopter's numbers (`Helicopter.ep`).
fn helicopter() -> AirLean {
    AirLean {
        front: Axis {
            top: 30.0,
            accel: 30.0,
            decel: 30.0,
        },
        right: Axis {
            top: 30.0,
            accel: 30.0,
            decel: 30.0,
        },
        pitch: Spin {
            speed: 20.0_f32.to_radians(),
            accel: 500.0_f32.to_radians(),
        },
        bank: Spin {
            speed: 20.0_f32.to_radians(),
            accel: 1000.0_f32.to_radians(),
        },
        rule_pitch: Some(LeanRule {
            max: 45.0,
            drag: 2.0,
        }),
        rule_bank: Some(LeanRule {
            max: 60.0,
            drag: 0.5,
        }),
    }
}

fn fly(lean: &AirLean, state: &mut Lean, velocity: Vec3, yaw: f32, seconds: f32) {
    for _ in 0..(seconds / DT) as u32 {
        lean.step(state, velocity, yaw, GRAVITY, DT);
    }
}

#[test]
fn a_helicopter_cruising_forwards_has_its_nose_down() {
    let lean = helicopter();
    let mut state = Lean::default();
    // Heading 0 faces -Z; it starts at full speed at once.
    fly(&lean, &mut state, Vec3::new(0.0, 0.0, -30.0), 0.0, 5.0);
    // Felt: the drag 2 x 30 = 60 along the front over gravity 20: 71.6 degrees of tilt, half of
    // it (45 over 90) is the lean.
    let degrees = state.pitch.to_degrees();
    assert!(
        (degrees + 35.8).abs() < 0.5,
        "the nose is down by 35.8 degrees, not {degrees}"
    );
    assert!(state.bank.abs() < 1e-3, "going straight it does not bank");
    // It does not turn faster than its pitch motor (20 degrees a second): one second in, at most 20.
    let mut early = Lean::default();
    fly(&lean, &mut early, Vec3::new(0.0, 0.0, -30.0), 0.0, 1.0);
    assert!(early.pitch.to_degrees() > -20.5);
}

#[test]
fn a_hovering_helicopter_is_level_and_one_that_stops_levels_out() {
    let lean = helicopter();
    let mut state = Lean::default();
    fly(&lean, &mut state, Vec3::ZERO, 0.0, 2.0);
    assert!(state.is_level());
    fly(&lean, &mut state, Vec3::new(0.0, 0.0, -30.0), 0.0, 4.0);
    assert!(state.pitch < -0.3);
    fly(&lean, &mut state, Vec3::ZERO, 0.0, 6.0);
    assert!(state.is_level(), "pitch {}", state.pitch);
}

#[test]
fn it_banks_towards_the_side_it_goes() {
    let lean = helicopter();
    // Going to its right (heading 0: +X is the right): the right side goes down.
    let mut right = Lean::default();
    fly(&lean, &mut right, Vec3::new(20.0, 0.0, 0.0), 0.0, 4.0);
    assert!(right.bank < -0.1, "bank {}", right.bank);
    let mut left = Lean::default();
    fly(&lean, &mut left, Vec3::new(-20.0, 0.0, 0.0), 0.0, 4.0);
    assert!(left.bank > 0.1, "bank {}", left.bank);
    assert!((left.bank + right.bank).abs() < 1e-3);
}

#[test]
fn a_jump_in_speed_cannot_throw_it_on_its_nose() {
    let lean = helicopter();
    let mut state = Lean::default();
    // One tick from standing to 100 m/s: the speeding up counts as at most the motor's 30.
    lean.step(&mut state, Vec3::new(0.0, 0.0, -100.0), 0.0, GRAVITY, DT);
    // After a tick the pitch motor has hardly moved, and what it wants is no more than the
    // lean of a cruise at that speed.
    assert!(state.pitch > -0.02, "pitch {}", state.pitch);
    let wanted_cap = -45.0_f32.to_radians();
    assert!(state.pitch > wanted_cap);
}

#[test]
fn the_rotation_turns_then_pitches_then_banks() {
    let state = Lean {
        pitch: -0.5,
        bank: 0.25,
        ..Lean::default()
    };
    let rotation = state.rotation(1.0);
    let forward = rotation * Vec3::NEG_Z;
    // Nose down: the front points down; the heading is untouched.
    assert!(forward.y < -0.3);
    let heading = (-forward.x).atan2(-forward.z);
    assert!((heading - 1.0).abs() < 1e-4, "heading {heading}");
    // A level one is the plain turn.
    let level = Lean::default().rotation(1.0);
    assert!(level.angle_between(Quat::from_rotation_y(1.0)) < 1e-5);
}

/// The retail files (data-gated): the lean the original's aircraft of `1_4_approachingcity` ask
/// for. The helicopter pitches and banks, the mental fighter only banks, the Simba bomber and the
/// dropship pitch less than the helicopter.
#[test]
fn the_retail_aircraft_lean_as_their_files_say() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    use ss2_vfs::Vfs;
    let read = |stem: &str| {
        let path = format!("Content/SeriousSam2/Databases/Puppets/Vehicles/{stem}.ep");
        let bytes = vfs
            .read(&ss2_vfs::VfsPath::new(&path).unwrap())
            .expect("the file");
        let params = ss2_format_ep::EntityParams::from_bytes(&bytes).expect("it parses");
        AirLean::read(&params.root).unwrap_or_else(|| panic!("{stem} leans"))
    };
    let heli = read("Helicopter");
    assert_eq!(heli.rule_pitch.map(|r| (r.max, r.drag)), Some((45.0, 2.0)));
    assert_eq!(heli.rule_bank.map(|r| (r.max, r.drag)), Some((60.0, 0.5)));
    let fighter = read("Fighter02_Mental");
    assert_eq!(fighter.rule_pitch, None);
    assert_eq!(
        fighter.rule_bank.map(|r| (r.max, r.drag)),
        Some((45.0, 0.0))
    );
    assert_eq!(fighter.front.accel, 500.0);
    let bomber = read("Simba_Bomber");
    assert_eq!(bomber.rule_pitch.map(|r| r.max), Some(20.0));
    assert_eq!(read("Dropship_Mental").rule_bank.map(|r| r.max), Some(60.0));
}
