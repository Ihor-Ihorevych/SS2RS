//! Property tests of the player's walker (roadmap T07-025b), on closed hand-built worlds with random inputs.
//!
//! * **No tunnelling.** In a room with thin walls, a thin floor and a thin ceiling, whatever the keys, the frame time,
//!   the power-ups and the launches (to many times the running speed), the body is inside the room after every step.
//! * **No sticking in corners.** Pushed into a wedge of any angle, jumping or not, the body walks out again.
//! * **The same trace.** The same inputs give the same bits of position and velocity, run again and on two threads.
//!
//! They do not cover moving colliders, water or slopes. A failing case is shrunk and printed, not saved (as in
//! `properties.rs`).

use proptest::prelude::*;
use ss2_core::math::{Vec2, Vec3};
use ss2_physics::controller::{AirControl, MAX_FRAME, WalkConfig, WalkInput, Walker};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

const GRAVITY: Vec3 = Vec3::new(0.0, -30.0, 0.0);
/// Half the width of the room, and its height.
const HALF: f32 = 6.0;
const ROOF: f32 = 8.0;
/// The thickness of its walls, floor and ceiling.
const THIN: f32 = 0.02;
/// How deep into a surface the body may be seen at the end of a step.
const SLACK: f32 = 0.05;
/// A launch of up to this much along each axis, metres per second: far above any run, fall or jump pad of play.
const LAUNCH: f32 = 150.0;
const CFG: WalkConfig = WalkConfig::PROVISIONAL;

fn world(triangles: &[[Vec3; 3]]) -> QueryWorld {
    let vertices: Vec<Vec3> = triangles.iter().flatten().copied().collect();
    let indices: Vec<u32> = (0..vertices.len() as u32).collect();
    let mesh = TriMesh::new(&vertices, &indices).expect("the mesh builds");
    let n = mesh.triangle_count();
    let mut world = QueryWorld::new();
    world
        .set_static(mesh, vec![PhysMaterialId(0); n])
        .expect("one material a triangle");
    world
}

fn quad([a, b, c, d]: [Vec3; 4]) -> [[Vec3; 3]; 2] {
    [[a, b, c], [a, c, d]]
}

fn solid(min: Vec3, max: Vec3) -> Vec<[Vec3; 3]> {
    let p = |x: bool, y: bool, z: bool| {
        Vec3::new(
            if x { max.x } else { min.x },
            if y { max.y } else { min.y },
            if z { max.z } else { min.z },
        )
    };
    let (o, i) = (false, true);
    [
        [p(o, o, o), p(i, o, o), p(i, i, o), p(o, i, o)],
        [p(o, o, i), p(o, i, i), p(i, i, i), p(i, o, i)],
        [p(o, o, o), p(o, o, i), p(i, o, i), p(i, o, o)],
        [p(o, i, o), p(i, i, o), p(i, i, i), p(o, i, i)],
        [p(o, o, o), p(o, i, o), p(o, i, i), p(o, o, i)],
        [p(i, o, o), p(i, o, i), p(i, i, i), p(i, i, o)],
    ]
    .into_iter()
    .flat_map(quad)
    .collect()
}

/// The closed room, the inner faces of which are at `±HALF`, 0 and `ROOF`.
fn room() -> Vec<[Vec3; 3]> {
    let out = HALF + THIN;
    let mut t = solid(Vec3::new(-out, -THIN, -out), Vec3::new(out, 0.0, out));
    t.extend(solid(
        Vec3::new(-out, ROOF, -out),
        Vec3::new(out, ROOF + THIN, out),
    ));
    for side in [-1.0, 1.0] {
        let (a, b) = (side * HALF, side * out);
        t.extend(solid(
            Vec3::new(a.min(b), 0.0, -out),
            Vec3::new(a.max(b), ROOF, out),
        ));
        t.extend(solid(
            Vec3::new(-out, 0.0, a.min(b)),
            Vec3::new(out, ROOF, a.max(b)),
        ));
    }
    t
}

/// One frame of play: the keys, the frame time, and a launch thrown before it.
#[derive(Clone, Copy, Debug)]
struct Frame {
    input: WalkInput,
    dt: f32,
    launch: Option<Vec3>,
}

fn frame() -> impl Strategy<Value = Frame> {
    let keys = (
        -1.0f32..=1.0,
        -1.0f32..=1.0,
        -3.2f32..3.2,
        any::<[bool; 3]>(),
        any::<[bool; 2]>(),
    );
    let thrown = prop::option::weighted(
        0.05,
        (-LAUNCH..LAUNCH, -LAUNCH..LAUNCH, -LAUNCH..LAUNCH)
            .prop_map(|(x, y, z)| Vec3::new(x, y, z)),
    );
    (keys, 0.001f32..=MAX_FRAME, thrown).prop_map(
        |((x, y, yaw, [jump, crouch, sprint], [fast, high]), dt, launch)| Frame {
            input: WalkInput {
                wish: Vec2::new(x, y),
                yaw,
                jump,
                crouch,
                sprint,
                // The "serious speed" and "serious jump" power-ups.
                speed_multiplier: if fast { 2.0 } else { 1.0 },
                jump_multiplier: if high { 3.8 } else { 1.0 },
                ..WalkInput::default()
            },
            dt,
            launch,
        },
    )
}

/// Frames held for a while, so that the body gets somewhere.
fn frames() -> impl Strategy<Value = Vec<Frame>> {
    prop::collection::vec((frame(), 1usize..30), 1..16).prop_map(|held| {
        held.into_iter()
            .flat_map(|(f, n)| {
                let calm = Frame { launch: None, ..f };
                std::iter::once(f).chain(std::iter::repeat_n(calm, n - 1))
            })
            .collect()
    })
}

const PAD: AirControl = AirControl {
    period: 2.0,
    factor: 1.0,
    velocity_multiplier: 2.0,
};

fn play(world: &QueryWorld, walker: &mut Walker, f: &Frame) {
    if let Some(velocity) = f.launch {
        walker.launch(velocity, PAD);
    }
    walker.step(world, &CFG, GRAVITY, &f.input, f.dt);
}

/// Position, velocity and grounded, as bits.
type State = ([u32; 3], [u32; 3], bool);

fn trace(world: &QueryWorld, start: Vec3, frames: &[Frame]) -> Vec<State> {
    let mut walker = Walker::new(start);
    frames
        .iter()
        .map(|f| {
            play(world, &mut walker, f);
            (
                walker.position.to_array().map(f32::to_bits),
                walker.velocity.to_array().map(f32::to_bits),
                walker.grounded,
            )
        })
        .collect()
}

/// Why the body at `p`, `height` tall, is not in the room, if it is not.
fn outside(p: Vec3, height: f32) -> Option<&'static str> {
    let wall = HALF - CFG.radius + SLACK;
    if p.x.abs() > wall || p.z.abs() > wall {
        Some("in or past a wall")
    } else if p.y < -SLACK {
        Some("under the floor")
    } else if p.y + height > ROOF + SLACK {
        Some("in or past the ceiling")
    } else {
        None
    }
}

/// A wedge of two walls meeting at the origin and opening towards +Z, each `half_angle` from the Z axis, on a floor.
fn wedge(half_angle: f32) -> QueryWorld {
    let mut t = solid(Vec3::new(-40.0, -1.0, -40.0), Vec3::new(40.0, 0.0, 40.0));
    let (s, c) = half_angle.sin_cos();
    for side in [-1.0, 1.0] {
        let end = Vec3::new(side * s, 0.0, c) * 30.0;
        let up = Vec3::Y * 8.0;
        t.extend(quad([Vec3::ZERO, end, end + up, up]));
    }
    world(&t)
}

fn walk(yaw: f32, jump: bool) -> WalkInput {
    WalkInput {
        wish: Vec2::new(0.0, 1.0),
        yaw,
        jump,
        ..WalkInput::default()
    }
}

/// Push a body into the wedge's corner as `aim` says (the way it looks, whether it jumps, for how many steps), let it
/// land, and walk it out for a second and a half. `Err` says how it stuck.
fn out_of_the_corner(
    half_angle: f32,
    depth: f32,
    aim: &[(f32, bool, usize)],
) -> Result<(), String> {
    const DT: f32 = 1.0 / 60.0;
    let world = wedge(half_angle);
    let mut walker = Walker::new(Vec3::new(0.0, 0.01, depth));
    for &(yaw, jump, n) in aim {
        for i in 0..n {
            // The key is let go now and then, so that holding it jumps more than once.
            walker.step(&world, &CFG, GRAVITY, &walk(yaw, jump && i % 20 < 10), DT);
        }
    }
    // A body in the middle of a jump still flies at the corner and cannot turn round: the way out begins on the floor.
    for _ in 0..120 {
        if walker.grounded {
            break;
        }
        walker.step(&world, &CFG, GRAVITY, &WalkInput::default(), DT);
    }
    let from = walker.position;
    if !walker.grounded {
        return Err(format!("did not land: {from}"));
    }
    if from.z <= 0.0 {
        return Err(format!("through the corner: {from}"));
    }
    for _ in 0..90 {
        walker.step(
            &world,
            &CFG,
            GRAVITY,
            &walk(std::f32::consts::PI, false),
            DT,
        );
    }
    let out = walker.position.z - from.z;
    if out > 6.0 {
        Ok(())
    } else {
        Err(format!(
            "walked only {out} m out of the corner, from {from}"
        ))
    }
}

/// Found by CI on 2026-12-24: the push ends in the middle of a jump at the corner.
#[test]
fn a_jump_at_the_corner_ends_before_the_body_walks_out() {
    assert_eq!(
        out_of_the_corner(1.239_965_4, 5.945_981, &[(0.0, true, 41)]),
        Ok(())
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn the_body_never_leaves_a_thin_walled_room(
        x in -4.0f32..4.0,
        z in -4.0f32..4.0,
        frames in frames(),
    ) {
        let world = world(&room());
        let mut walker = Walker::new(Vec3::new(x, 0.01, z));
        for (i, f) in frames.iter().enumerate() {
            play(&world, &mut walker, f);
            let height = if walker.crouched() {
                CFG.crouch_height
            } else {
                CFG.height
            };
            let why = outside(walker.position, height);
            prop_assert!(why.is_none(), "frame {i}: {why:?} at {}", walker.position);
        }
    }

    #[test]
    fn a_body_pushed_into_a_corner_walks_out_again(
        half_angle in 0.15f32..1.45,
        depth in 3.0f32..6.0,
        // Off the bisector, towards one wall or the other, changing as it pushes.
        aim in prop::collection::vec((-1.2f32..1.2, any::<bool>(), 5usize..60), 1..6),
    ) {
        let walked = out_of_the_corner(half_angle, depth, &aim);
        prop_assert!(walked.is_ok(), "{}", walked.unwrap_err());
    }

    #[test]
    fn the_same_inputs_give_the_same_trace_on_any_thread(
        x in -4.0f32..4.0,
        z in -4.0f32..4.0,
        frames in frames(),
    ) {
        let mut triangles = room();
        // Something to step onto, to jump onto and to slide around.
        triangles.extend(solid(Vec3::new(-2.0, 0.0, -2.0), Vec3::new(-1.0, 0.15, 2.0)));
        triangles.extend(solid(Vec3::new(1.0, 0.0, -1.0), Vec3::new(2.0, 1.2, 1.0)));
        let world = world(&triangles);
        let start = Vec3::new(x, 1.3, z);
        let first = trace(&world, start, &frames);
        prop_assert_eq!(&first, &trace(&world, start, &frames), "run again");
        let threads = std::thread::scope(|s| {
            let a = s.spawn(|| trace(&world, start, &frames));
            let b = s.spawn(|| trace(&world, start, &frames));
            [a.join().expect("no panic"), b.join().expect("no panic")]
        });
        for other in &threads {
            prop_assert_eq!(&first, other, "on another thread");
        }
    }
}

/// The room test is not vacuous: its launches would carry a body moved without sweeps through a wall in one frame,
/// and the walker stays in.
#[test]
fn a_launch_at_a_wall_would_tunnel_without_the_sweeps() {
    let world = world(&room());
    let start = Vec3::new(0.0, 2.0, 0.0);
    let velocity = Vec3::new(LAUNCH, 0.0, 0.0);
    assert!(outside(start + velocity * MAX_FRAME, CFG.height).is_some());
    let mut walker = Walker::new(start);
    walker.launch(velocity, PAD);
    for _ in 0..20 {
        walker.step(&world, &CFG, GRAVITY, &WalkInput::default(), MAX_FRAME);
        assert_eq!(
            outside(walker.position, CFG.height),
            None,
            "{}",
            walker.position
        );
    }
}
