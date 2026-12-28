//! The first half of a level load (roadmap T02-048), measured and compared, run by name on an install:
//!
//! - `SS2_DATA_DIR=... cargo test --release -p ss2-app --lib first_half_measure -- --ignored --nocapture`: how long
//!   [`Levels::load_to_play`] takes, for `SS2_MEASURE_LEVEL` (several with commas), `SS2_RUNS` times each after one
//!   thrown away. `SS2_LOAD_WORKERS` sets the helpers.
//! - `... first_half_compare ...`: that what is loaded is the same however many helpers read it, for every level of the
//!   install (or `SS2_MEASURE_LEVEL`'s): the scene, its textures, the session (as it starts, and after some seconds of
//!   play nobody touches) and the particle effects. It prints a number for each, to hold two builds against each other.
//! - `... first_half_given_up ...`: how long a load goes on after it was given up, at every 25 ms of it.

use std::fmt::{self, Write as _};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use super::*;

/// What is written to it, as one number.
#[derive(Default)]
struct Digest(DefaultHasher);

impl fmt::Write for Digest {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0.write(s.as_bytes());
        Ok(())
    }
}

fn digest(write: impl FnOnce(&mut Digest)) -> u64 {
    let mut out = Digest::default();
    write(&mut out);
    out.0.finish()
}

/// The parts of a level `levels` loaded, by name, each as a number.
fn parts(levels: &Levels, mut level: LoadedLevel) -> Vec<(&'static str, u64)> {
    let mut out = vec![
        ("scene", digest(|d| write!(d, "{:?}", level.scene).unwrap())),
        (
            "textures",
            digest(|d| {
                for t in &level.textures {
                    let looks = (t.width, t.height, t.repeat_u, t.repeat_v, t.border, t.cube);
                    (looks, t.format, &t.mips).hash(&mut d.0);
                }
            }),
        ),
        ("file", digest(|d| level.wld_bytes.hash(&mut d.0))),
    ];
    let Some(prepared) = level.prepared.take() else {
        return out;
    };
    let Prepared {
        mut session,
        particles,
    } = *prepared;
    if let Some((particles, vfs)) = particles.zip(levels.vfs()) {
        let read = |p: &LevelParticles| digest(|d| p.fingerprint(true, d).unwrap());
        let effects = read(&particles);
        out.push(("effects", effects));
        // Those a saved game has, whose state is laid over the level's: here it is the level's own.
        let anew = particles.begun_anew(session.scene(), session.gameplay(), vfs);
        assert_eq!(read(&anew), effects);
    }
    let state = |session: &PlaySession| digest(|d| d.0.write(&session.save_state().unwrap()));
    out.push(("session", state(&session)));
    session.respawn();
    for _ in 0..180 {
        session.update(&Default::default(), 1.0 / 60.0);
    }
    out.push(("played", state(&session)));
    out
}

fn install() -> Option<Levels> {
    let dir = ss2_testkit::game_data_dir().ok()?;
    let vfs = ss2_vfs::mount_install(&dir).expect("the install mounts");
    Some(Levels::new(Some(
        GameData::from_vfs(Arc::new(vfs)).unwrap(),
    )))
}

fn wanted(levels: &Levels) -> Vec<String> {
    match std::env::var("SS2_MEASURE_LEVEL") {
        Ok(ids) => ids.split(',').map(str::to_owned).collect(),
        Err(_) => levels.entries().into_iter().map(|e| e.id).collect(),
    }
}

fn load(levels: &Levels, id: &str, workers: usize) -> LoadedLevel {
    Crew::new(workers)
        .scope(|| levels.load_to_play(id, Difficulty::Normal, &mut |_| {}))
        .unwrap()
}

#[test]
#[ignore = "a measurement, run by name"]
fn first_half_measure() {
    let Some(levels) = install() else {
        eprintln!("SKIPPED (no SS2_DATA_DIR)");
        return;
    };
    let runs = std::env::var("SS2_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5usize);
    let workers = crate::load_ahead::worker_count();
    for id in wanted(&levels) {
        let mut times: Vec<u128> = (0..=runs)
            .map(|_| {
                let at = Instant::now();
                let level = load(&levels, &id, workers);
                let took = at.elapsed().as_millis();
                drop(level);
                took
            })
            .skip(1)
            .collect();
        times.sort_unstable();
        println!(
            "{id} helpers {workers} median {} ms of {times:?}",
            times[times.len() / 2]
        );
    }
}

#[test]
#[ignore = "a comparison over the install, run by name"]
fn first_half_compare() {
    let Some(levels) = install() else {
        eprintln!("SKIPPED (no SS2_DATA_DIR)");
        return;
    };
    let mut different = Vec::new();
    for id in wanted(&levels) {
        let one = parts(&levels, load(&levels, &id, 0));
        println!("{id} {one:x?}");
        let many = parts(&levels, load(&levels, &id, 4));
        if one != many {
            println!("{id} DIFFERS {many:x?}");
            different.push(id);
        }
    }
    assert!(different.is_empty(), "not the same: {different:?}");
}

#[test]
#[ignore = "a measurement, run by name"]
fn first_half_given_up() {
    let Some(levels) = install() else {
        eprintln!("SKIPPED (no SS2_DATA_DIR)");
        return;
    };
    let workers = crate::load_ahead::worker_count();
    for id in wanted(&levels) {
        for after in (0..).map(|n| Duration::from_millis(25 * n)) {
            let crew = Crew::new(workers);
            let given_up = std::sync::OnceLock::new();
            let result = std::thread::scope(|scope| {
                scope.spawn(|| {
                    std::thread::sleep(after);
                    crew.give_up();
                    given_up.set(Instant::now()).unwrap();
                });
                crew.run(|| levels.load_to_play(&id, Difficulty::Normal, &mut |_| {}))
                    .map(|level| assert!(level.is_ok()))
                    .map_err(|_| Instant::now())
            });
            let Err(ended) = result else {
                println!("{id}: loaded before {after:?} had passed");
                break;
            };
            let went_on = ended.saturating_duration_since(*given_up.get().unwrap());
            println!("{id}: given up after {after:?}, ended {went_on:?} later");
        }
    }
}
