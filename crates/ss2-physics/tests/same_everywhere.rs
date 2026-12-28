//! The same steps on every processor (roadmap T07-026, T08-026).
//!
//! In co-op each client walks its own player ahead of the host with the same controller; where the two disagree by more than
//! 2 cm the client is put right (`ss2_game::coop_predict`). So a phone (aarch64) and a PC (x86_64), or a Windows player and a
//! Linux server, must come to the same places from the same inputs. The controller uses `+ - * /` and square roots, which
//! every processor rounds alike, and one function that a system's own library may round differently in the last digit: the
//! sine and cosine of the view's angles.
//!
//! * `data/same_steps.txt` holds where [`RUNS`] players were every half second of ten, on Windows x86_64: 12 000 ticks of
//!   running, jumping, crouching and being thrown, over slopes, steps, walls and a low roof. The CI replays it on Linux and
//!   Windows (x86_64) and on macOS (aarch64). After a change of the controller that is meant, write it anew with
//!   `UPDATE_FIXTURES=1 cargo test -p ss2-physics --test same_everywhere`.
//! * The second test needs no other machine: it turns most angles by one last digit up or down, tick by tick, and looks how
//!   far a client gets from the host in half a second.
//!
//! Not covered: moving platforms and other bodies, water, and the rest of the simulation (which only the host runs).

use ss2_core::math::{Vec2, Vec3};
use ss2_physics::controller::{AirControl, WalkConfig, WalkInput, Walker};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

const RUNS: u32 = 20;
const TICKS: u32 = 600;
/// Every how many ticks the reference has a line.
const EVERY: u32 = 30;
const DT: f32 = 1.0 / 60.0;
const GRAVITY: Vec3 = Vec3::new(0.0, -30.0, 0.0);
/// Two places are the same when they are this close, metres.
const SAME: f32 = 0.001;
/// Players who may end somewhere else: a foot that just catches an edge, or just does not, steps to another place (2 to 12 mm in
/// that tick), and nobody puts these players right for the rest of their ten seconds.
const STRAYS: usize = 3;
/// What the game puts right, metres: `ss2_game::coop_predict::POSITION_TOLERANCE`.
const PUT_RIGHT: f32 = 0.02;
const REFERENCE: &str = include_str!("data/same_steps.txt");

/// Whole random numbers (SplitMix64), so that the inputs are the same bits everywhere.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u32) -> u32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % u64::from(sides)) as u32
    }

    /// One of the 129 steps from -1 to 1.
    fn axis(&mut self) -> f32 {
        self.roll(129) as f32 / 64.0 - 1.0
    }
}

fn quad(t: &mut Vec<Vec3>, [a, b, c, d]: [Vec3; 4]) {
    t.extend([a, b, c, a, c, d]);
}

fn block(t: &mut Vec<Vec3>, min: Vec3, max: Vec3) {
    let p = |x: u8, y: u8, z: u8| {
        let pick = |i: u8, lo: f32, hi: f32| if i == 0 { lo } else { hi };
        Vec3::new(
            pick(x, min.x, max.x),
            pick(y, min.y, max.y),
            pick(z, min.z, max.z),
        )
    };
    quad(t, [p(0, 0, 0), p(0, 1, 0), p(1, 1, 0), p(1, 0, 0)]);
    quad(t, [p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)]);
    quad(t, [p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)]);
    quad(t, [p(0, 1, 0), p(0, 1, 1), p(1, 1, 1), p(1, 1, 0)]);
    quad(t, [p(0, 0, 0), p(0, 0, 1), p(0, 1, 1), p(0, 1, 0)]);
    quad(t, [p(1, 0, 0), p(1, 1, 0), p(1, 1, 1), p(1, 0, 1)]);
}

/// A walled yard, 64 m a side: hilly ground, a stair, pillars and a low roof to crawl under.
fn yard() -> QueryWorld {
    const CELLS: i32 = 16;
    const CELL: f32 = 4.0;
    const HALF: f32 = CELLS as f32 * CELL * 0.5;
    let mut dice = Dice(7);
    let heights: Vec<f32> = (0..(CELLS + 1) * (CELLS + 1))
        .map(|_| dice.roll(33) as f32 / 16.0)
        .collect();
    let at = |x: i32, z: i32| {
        let y = heights[(z * (CELLS + 1) + x) as usize];
        Vec3::new(x as f32 * CELL - HALF, y, z as f32 * CELL - HALF)
    };
    let mut t = Vec::new();
    for z in 0..CELLS {
        for x in 0..CELLS {
            quad(
                &mut t,
                [at(x, z), at(x, z + 1), at(x + 1, z + 1), at(x + 1, z)],
            );
        }
    }
    for side in [-1.0, 1.0] {
        let (near, far) = (side * HALF, side * (HALF + 1.0));
        let (lo, hi) = (near.min(far), near.max(far));
        block(
            &mut t,
            Vec3::new(lo, -4.0, -HALF),
            Vec3::new(hi, 40.0, HALF),
        );
        block(
            &mut t,
            Vec3::new(-HALF, -4.0, lo),
            Vec3::new(HALF, 40.0, hi),
        );
    }
    for step in 0..10 {
        let i = step as f32;
        block(
            &mut t,
            Vec3::new(4.0 + i * 0.5, -1.0, -6.0),
            Vec3::new(14.0, 2.25 + i * 0.25, 0.0),
        );
    }
    for _ in 0..24 {
        let (x, z) = (dice.axis() * 28.0, dice.axis() * 28.0);
        block(
            &mut t,
            Vec3::new(x, -1.0, z),
            Vec3::new(x + 1.5, 5.0, z + 1.0),
        );
    }
    block(
        &mut t,
        Vec3::new(-20.0, 3.5, 6.0),
        Vec3::new(-6.0, 4.0, 18.0),
    );
    let indices: Vec<u32> = (0..t.len() as u32).collect();
    let mesh = TriMesh::new(&t, &indices).expect("the mesh builds");
    let materials = vec![PhysMaterialId(0); mesh.triangle_count()];
    let mut world = QueryWorld::new();
    world
        .set_static(mesh, materials)
        .expect("one material a triangle");
    world
}

const PAD: AirControl = AirControl {
    period: 2.0,
    factor: 1.0,
    velocity_multiplier: 2.0,
};

/// What one player does in a tick: his keys, and what throws him before it.
#[derive(Clone, Copy, Default)]
struct Frame {
    keys: WalkInput,
    throw: Option<Vec3>,
}

/// One player's ten seconds: `each` is told the tick, the player after it and what he did in it.
fn play(world: &QueryWorld, run: u32, mut each: impl FnMut(u32, &Walker, Frame)) {
    let mut dice = Dice(1000 + u64::from(run));
    let mut walker = Walker::new(Vec3::new(dice.axis() * 24.0, 8.0, dice.axis() * 24.0));
    let mut frame = Frame::default();
    let mut spin = 0.0;
    for tick in 1..=TICKS {
        frame.throw = None;
        if tick % 20 == 1 {
            frame.keys.wish = if dice.roll(6) == 0 {
                Vec2::new(dice.axis(), dice.axis())
            } else {
                Vec2::new(dice.roll(3) as f32 - 1.0, 1.0)
            };
            frame.keys.jump = dice.roll(4) == 0;
            frame.keys.crouch = dice.roll(6) == 0;
            frame.keys.sprint = dice.roll(2) == 0;
            spin = dice.axis() / 32.0;
            if dice.roll(12) == 0 {
                frame.throw = Some(Vec3::new(dice.axis() * 12.0, 16.0, dice.axis() * 12.0));
            }
        }
        frame.keys.yaw += spin;
        step(world, &mut walker, &frame);
        each(tick, &walker, frame);
    }
}

fn step(world: &QueryWorld, walker: &mut Walker, frame: &Frame) {
    if let Some(throw) = frame.throw {
        walker.launch(throw, PAD);
    }
    walker.step(world, &WalkConfig::PROVISIONAL, GRAVITY, &frame.keys, DT);
}

/// Where one player is at every [`EVERY`]th tick.
fn places(world: &QueryWorld, run: u32) -> Vec<Vec3> {
    let mut out = Vec::new();
    play(world, run, |tick, walker, _| {
        if tick.is_multiple_of(EVERY) {
            out.push(walker.position);
        }
    });
    out
}

fn lines(world: &QueryWorld) -> String {
    let mut out = String::new();
    for run in 0..RUNS {
        for (p, i) in places(world, run).iter().zip(1u32..) {
            out.push_str(&format!("{run} {} {} {} {}\n", i * EVERY, p.x, p.y, p.z));
        }
    }
    out
}

#[test]
fn the_same_inputs_lead_to_the_same_places_on_this_processor() {
    let world = yard();
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/same_steps.txt");
        std::fs::write(path, lines(&world)).expect("the reference is written");
        return;
    }
    let walked: Vec<Vec<Vec3>> = (0..RUNS).map(|run| places(&world, run)).collect();
    let mut farthest = vec![0.0f32; walked.len()];
    let (mut other_digits, mut seen) = (0, 0);
    for line in REFERENCE.lines() {
        let n: Vec<f32> = line
            .split_whitespace()
            .map(|t| t.parse().expect("a number"))
            .collect();
        let [run, tick, x, y, z] = n[..] else {
            panic!("a line of the reference: {line:?}")
        };
        let here = walked[run as usize][(tick as u32 / EVERY) as usize - 1];
        let there = Vec3::new(x, y, z);
        farthest[run as usize] = farthest[run as usize].max(here.distance(there));
        other_digits += usize::from(here != there);
        seen += 1;
    }
    assert_eq!(seen, RUNS * TICKS / EVERY, "the reference is whole");
    println!(
        "{}-{}: {other_digits} of {seen} places differ in some digit; the farthest of each player, metres: {farthest:?}",
        std::env::consts::ARCH,
        std::env::consts::OS
    );
    let strays = farthest.iter().filter(|off| **off > SAME).count();
    assert!(
        strays <= STRAYS,
        "{strays} of {RUNS} players walked elsewhere: {farthest:?} (a change of the controller? see the top of this file)"
    );
}

#[test]
fn an_angle_rounded_differently_is_nothing_the_host_has_to_put_right() {
    let world = yard();
    let mut worst = 0.0f32;
    for run in 0..RUNS {
        let mut dice = Dice(u64::from(run));
        let mut client: Option<Walker> = None;
        play(&world, run, |tick, host, mut frame| {
            if let Some(client) = &mut client {
                let yaw = &mut frame.keys.yaw;
                *yaw = match dice.roll(3) {
                    0 => yaw.next_up(),
                    1 => yaw.next_down(),
                    _ => *yaw,
                };
                step(&world, client, &frame);
                worst = worst.max(client.position.distance(host.position));
            }
            if tick.is_multiple_of(EVERY) {
                client = Some(host.clone());
            }
        });
    }
    println!("the farthest a client was from the host: {worst} m");
    assert!(worst < PUT_RIGHT, "{worst} m");
}
