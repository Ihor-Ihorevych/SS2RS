//! Movement validation harness (T07-019): replays a recording of the player's inputs through the
//! player controller and reports the positional error of every tick.
//!
//! A recording is a CSV of numbers with a header. Columns are found by name, so a capture of
//! `tools/oracle` (`docs/ORACLE_HARNESS.md`) works once the input columns are added to it:
//!
//! * time: `sim.now_s`, else `t_wall_s`, seconds;
//! * position of the feet, world axes: `player.pos.x`, `player.pos.y`, `player.pos.z`;
//! * input held during the tick that ends at the row: `wish_x` (right), `wish_y` (forward), `yaw`
//!   (radians, 0 looks down -Z), `jump`, `crouch` (0 or 1); a missing column is zero.
//!
//! The world is one flat floor at the height of the first row, where the walker starts at rest: a
//! recording made against walls or slopes does not replay.
//!
//! `data/walk_replay.csv` is our own: hand-written inputs and the positions this controller gave
//! for them. It guards against drift, it is **not** a measurement of the original. To compare with
//! one, set `SS2_REPLAY_CSV` to its path (and `SS2_REPLAY_LIMIT` to the metres allowed).

use ss2_core::math::{Vec2, Vec3};
use ss2_physics::controller::{WalkConfig, WalkInput, Walker};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

const OURS: &str = include_str!("data/walk_replay.csv");
/// Metres a tick may be off in our own recording (it is written to three decimals).
const OUR_LIMIT: f32 = 0.005;
const GRAVITY: Vec3 = Vec3::new(0.0, -30.0, 0.0);

/// One row: its time, the input held up to it and where the player was then.
struct Row {
    time: f64,
    input: WalkInput,
    at: Vec3,
}

fn parse(text: &str) -> Result<Vec<Row>, String> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header: Vec<&str> = lines
        .next()
        .ok_or("empty recording")?
        .split(',')
        .map(str::trim)
        .collect();
    let column = |name: &str| header.iter().position(|h| *h == name);
    let time = column("sim.now_s")
        .or_else(|| column("t_wall_s"))
        .ok_or("no time column")?;
    let mut axes = [0; 3];
    for (axis, name) in axes
        .iter_mut()
        .zip(["player.pos.x", "player.pos.y", "player.pos.z"])
    {
        *axis = column(name).ok_or_else(|| format!("no column {name}"))?;
    }
    let inputs = ["wish_x", "wish_y", "yaw", "jump", "crouch"].map(column);
    let mut rows = Vec::new();
    for (number, line) in lines.enumerate() {
        let cells: Vec<&str> = line.split(',').map(str::trim).collect();
        let cell = |i: usize| -> Result<f64, String> {
            cells
                .get(i)
                .and_then(|c| c.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("row {number}: no number in column {}", header[i]))
        };
        let held = |i: usize| inputs[i].map_or(Ok(0.0), cell).map(|v| v as f32);
        rows.push(Row {
            time: cell(time)?,
            input: WalkInput {
                wish: Vec2::new(held(0)?, held(1)?),
                yaw: held(2)?,
                jump: held(3)? != 0.0,
                crouch: held(4)? != 0.0,
                speed_multiplier: 1.0,
                jump_multiplier: 1.0,
                ..WalkInput::default()
            },
            at: Vec3::new(
                cell(axes[0])? as f32,
                cell(axes[1])? as f32,
                cell(axes[2])? as f32,
            ),
        });
    }
    Ok(rows)
}

/// A kilometre of floor with its top at `y`, around `middle`.
fn floor(middle: Vec3) -> QueryWorld {
    let corner = |x: f32, z: f32| Vec3::new(middle.x + x, middle.y, middle.z + z);
    let vertices = [
        corner(-500.0, -500.0),
        corner(-500.0, 500.0),
        corner(500.0, 500.0),
        corner(500.0, -500.0),
    ];
    let mesh = TriMesh::new(&vertices, &[0, 1, 2, 0, 2, 3]).expect("the floor builds");
    let materials = vec![PhysMaterialId(0); mesh.triangle_count()];
    let mut world = QueryWorld::new();
    world
        .set_static(mesh, materials)
        .expect("one material a triangle");
    world
}

/// The distance between the recording and the controller at every tick after the first row.
fn replay(rows: &[Row], cfg: &WalkConfig) -> Vec<f32> {
    let Some(first) = rows.first() else {
        return Vec::new();
    };
    let world = floor(first.at);
    let mut walker = Walker::new(first.at);
    rows.windows(2)
        .map(|w| {
            let dt = (w[1].time - w[0].time) as f32;
            walker.step(&world, cfg, GRAVITY, &w[1].input, dt);
            walker.position.distance(w[1].at)
        })
        .collect()
}

/// Prints every tick's error and returns the worst, with its tick.
fn report(errors: &[f32]) -> (usize, f32) {
    for (tick, error) in errors.iter().enumerate() {
        println!("tick {} error {error:.4} m", tick + 1);
    }
    let worst = errors
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or((0, 0.0), |(i, e)| (i + 1, e));
    let mean = errors.iter().sum::<f32>() / errors.len().max(1) as f32;
    println!(
        "{} ticks, mean {mean:.4} m, worst {:.4} m at tick {}",
        errors.len(),
        worst.1,
        worst.0
    );
    worst
}

#[test]
fn our_recording_replays_within_the_limit() {
    let rows = parse(OURS).expect("our recording reads");
    assert!(rows.len() > 100, "{}", rows.len());
    let (tick, worst) = report(&replay(&rows, &WalkConfig::PROVISIONAL));
    assert!(worst <= OUR_LIMIT, "{worst} m at tick {tick}");
}

#[test]
fn a_slower_controller_is_caught() {
    let rows = parse(OURS).expect("our recording reads");
    let cfg = WalkConfig {
        speed: WalkConfig::PROVISIONAL.speed - 0.1,
        ..WalkConfig::PROVISIONAL
    };
    let (_, worst) = report(&replay(&rows, &cfg));
    assert!(worst > OUR_LIMIT, "{worst}");
}

/// The recording of the environment variable `SS2_REPLAY_CSV`, when there is one.
#[test]
fn a_recording_given_by_the_environment_replays_within_its_limit() {
    let Ok(path) = std::env::var("SS2_REPLAY_CSV") else {
        println!("SS2_REPLAY_CSV is not set: nothing to replay");
        return;
    };
    let limit: f32 = std::env::var("SS2_REPLAY_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.25);
    let text = std::fs::read_to_string(&path).expect("the recording reads");
    let rows = parse(&text).unwrap_or_else(|e| panic!("{path}: {e}"));
    let (tick, worst) = report(&replay(&rows, &WalkConfig::PROVISIONAL));
    assert!(worst <= limit, "{worst} m at tick {tick}, limit {limit}");
}

/// Writes the positions of `data/walk_replay.csv` again from its inputs, after a deliberate change
/// of the controller: `cargo test -p ss2-physics --test movement_replay -- --ignored`.
#[test]
#[ignore = "rewrites the recording"]
fn record_our_positions() {
    let rows = parse(OURS).expect("our recording reads");
    let world = floor(rows[0].at);
    let mut walker = Walker::new(rows[0].at);
    let mut out = String::from(
        "sim.now_s,wish_x,wish_y,yaw,jump,crouch,player.pos.x,player.pos.y,player.pos.z\n",
    );
    let mut before = rows[0].time;
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            let dt = (row.time - before) as f32;
            walker.step(&world, &WalkConfig::PROVISIONAL, GRAVITY, &row.input, dt);
        }
        before = row.time;
        let (input, at) = (&row.input, walker.position);
        out += &format!(
            "{:.4},{},{},{},{},{},{:.3},{:.3},{:.3}\n",
            row.time,
            input.wish.x,
            input.wish.y,
            input.yaw,
            u8::from(input.jump),
            u8::from(input.crouch),
            at.x,
            at.y,
            at.z
        );
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/walk_replay.csv");
    std::fs::write(path, out).expect("the recording is written");
}
