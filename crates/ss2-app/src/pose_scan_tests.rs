//! T09-881, the pose scan (data and GPU gated; `docs/SCENARIOS.md`, "Nobody jerks"): characters are put through what they
//! do in play, windowless, at 60 and 144 frames a second, and the pose of every drawn frame is written down, bone by
//! bone, in the character's own frame and in the world. A jerk is a bone whose step from one frame to the next is far
//! more than the steps round it, one that goes there and back, a body that holds still for frames and then jumps (an
//! animation that runs slower than the frames), or a root that steps unevenly. The judging is pure and unit-tested here;
//! the walk of the characters is the app's own (`rebuild`, `carry_over` and `pose` of `puppet_render`).
//!
//! ```text
//! SS2_DATA_DIR=... SS2_POSES=1 cargo test --release -p ss2-app --lib the_pose_scan -- --nocapture
//! ```

use ss2_core::math::{Mat4, Quat, Vec3};

/// A step of a bone in the character's own frame under this is no jerk, however much more than its neighbours it is: metres.
pub(crate) const POS_FLOOR: f32 = 0.05;
/// The same for a turn: radians.
pub(crate) const TURN_FLOOR: f32 = 0.35;
/// A jerk is this many times the steps round it.
pub(crate) const TIMES: f32 = 4.0;
/// Frames on each side that say what a bone's steps round a frame are.
pub(crate) const WINDOW: usize = 4;
/// A body that holds this many frames still while it was moving a few frames before and after is a stutter.
pub(crate) const HOLD: usize = 3;

/// One bone at one frame, in the character's own frame (the model's, before the draw's matrix).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BonePose {
    pub place: Vec3,
    pub turn: Quat,
}

impl BonePose {
    pub(crate) fn of(matrix: Mat4) -> Self {
        let (_, turn, place) = matrix.to_scale_rotation_translation();
        Self { place, turn }
    }
}

/// What one drawn frame of a character looked like.
#[derive(Clone, Debug)]
pub(crate) struct Sample {
    pub time: f32,
    pub bones: Vec<BonePose>,
    /// Where the draw's origin is in the world.
    pub root: Vec3,
    /// What the character does (the simulation's intent) and the clips under it, for the message.
    pub label: String,
    /// How far into its main clip the body is, seconds (0 where there is none).
    pub clock: f32,
    /// How far the clips of the state of this frame (their clocks and mixes) move each bone over the step to this frame,
    /// metres and radians: what the body would have done over it had nothing changed. Empty where it is not known (T09-882).
    pub own: Vec<(f32, f32)>,
}

/// What a find is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    /// A bone steps far more than the steps round it.
    Jerk,
    /// A bone is somewhere else for one frame and back.
    There,
    /// The whole body holds still for frames in the middle of a movement.
    Hold,
    /// The place of the draw holds still for frames while it moves on both sides: a walk at tick rate.
    RootHold,
    /// A bone that steps far more than the steps round it, but no more than the clip itself moves it over that very step
    /// (a stroke of the animation file, quick for a frame or two: not counted as a jerk, T09-882).
    Swing,
}

/// One find: the frame, what, how big (metres, or radians for `turn`) and which bones.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Find {
    pub frame: usize,
    pub what: What,
    pub step: f32,
    pub turn: f32,
    pub bones: Vec<usize>,
}

fn steps(samples: &[Sample], bone: usize) -> Vec<(f32, f32)> {
    let mut out = vec![(0.0, 0.0)];
    for pair in samples.windows(2) {
        // A body that changes its skeleton (a model swap) has no step there.
        let step = match (pair[0].bones.get(bone), pair[1].bones.get(bone)) {
            (Some(a), Some(b)) => (a.place.distance(b.place), a.turn.angle_between(b.turn)),
            _ => (0.0, 0.0),
        };
        out.push(step);
    }
    out
}

fn median(mut values: Vec<f32>) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

/// The steps round `frame` (not it), `WINDOW` on each side: their median.
fn round(series: &[f32], frame: usize) -> f32 {
    let lo = frame.saturating_sub(WINDOW).max(1);
    let hi = (frame + WINDOW + 1).min(series.len());
    median(
        (lo..hi)
            .filter(|&f| f != frame)
            .map(|f| series[f])
            .collect(),
    )
}

/// The finds of a run of frames of one character: bones that jerk, bones that go there and back, and holds.
pub(crate) fn scan(samples: &[Sample]) -> Vec<Find> {
    let mut finds: Vec<Find> = Vec::new();
    let Some(first) = samples.first() else {
        return finds;
    };
    let count = samples
        .iter()
        .map(|s| s.bones.len())
        .min()
        .unwrap_or(first.bones.len());
    if samples.len() < 2 * WINDOW + 2 {
        return finds;
    }
    let mut moved_total = vec![0.0_f32; samples.len()];
    let mut by_frame: std::collections::BTreeMap<(usize, u8), Find> =
        std::collections::BTreeMap::new();
    for bone in 0..count {
        let s = steps(samples, bone);
        let (pos, turn): (Vec<f32>, Vec<f32>) = s.iter().copied().unzip();
        for f in 1..samples.len() {
            moved_total[f] += pos[f];
        }
        for f in 1..samples.len() - 1 {
            let loud = pos[f] >= POS_FLOOR && pos[f] > TIMES * round(&pos, f) + 0.02;
            let spun = turn[f] >= TURN_FLOOR && turn[f] > TIMES * round(&turn, f) + 0.1;
            if !(loud || spun) {
                continue;
            }
            // What the clip itself does to this bone over this step, with the state this frame is drawn with: when that
            // is half of the step or more, the step is the animation's own and not ours.
            let own = samples[f].own.get(bone);
            let (own_pos, own_turn) = own.copied().unwrap_or((0.0, 0.0));
            let swing = own.is_some()
                && (!loud || own_pos >= 0.5 * pos[f])
                && (!spun || own_turn >= 0.5 * turn[f]);
            let (Some(&a), Some(&c)) = (
                samples[f - 1].bones.get(bone),
                samples[f + 1].bones.get(bone),
            ) else {
                continue;
            };
            let back = a.place.distance(c.place) < 0.4 * pos[f]
                && a.turn.angle_between(c.turn) < 0.4 * turn[f].max(0.01);
            let what = if swing {
                What::Swing
            } else if back {
                What::There
            } else {
                What::Jerk
            };
            let entry = by_frame.entry((f, what as u8)).or_insert(Find {
                frame: f,
                what,
                step: 0.0,
                turn: 0.0,
                bones: Vec::new(),
            });
            entry.step = entry.step.max(pos[f]);
            entry.turn = entry.turn.max(turn[f]);
            entry.bones.push(bone);
        }
    }
    finds.extend(by_frame.into_values());
    // A body that holds still for HOLD frames or more between movement on both sides.
    let moving = |f: usize| moved_total[f] > 0.01;
    let still = |f: usize| moved_total[f] < 1e-5;
    let mut f = 1;
    while f < samples.len() {
        if still(f) {
            let start = f;
            while f < samples.len() && still(f) {
                f += 1;
            }
            let held = f - start;
            let before = start.saturating_sub(WINDOW).max(1)..start;
            let after = f..(f + WINDOW).min(samples.len());
            let before_moves = before.clone().filter(|&k| moving(k)).count();
            let after_moves = after.clone().filter(|&k| moving(k)).count();
            // What a hold is worth: the body then catches up with a step well over the ones before.
            let usual: Vec<f32> = before
                .clone()
                .map(|k| moved_total[k])
                .filter(|m| *m > 0.01)
                .collect();
            let usual = usual.iter().sum::<f32>() / usual.len().max(1) as f32;
            let jump = moved_total.get(f).copied().unwrap_or(0.0) > 2.5 * usual;
            if held >= HOLD && before_moves >= 2 && after_moves >= 2 && jump {
                finds.push(Find {
                    frame: start,
                    what: What::Hold,
                    step: moved_total.get(f).copied().unwrap_or(0.0),
                    turn: 0.0,
                    bones: Vec::new(),
                });
            }
        } else {
            f += 1;
        }
    }
    // The same for the root.
    let root: Vec<f32> = (0..samples.len())
        .map(|f| {
            if f == 0 {
                0.0
            } else {
                samples[f].root.distance(samples[f - 1].root)
            }
        })
        .collect();
    let mut f = 1;
    while f < samples.len() {
        if root[f] < 1e-6 {
            let start = f;
            while f < samples.len() && root[f] < 1e-6 {
                f += 1;
            }
            let before = start.saturating_sub(WINDOW).max(1)..start;
            let after = f..(f + WINDOW).min(samples.len());
            let moves = |r: std::ops::Range<usize>| r.filter(|&k| root[k] > 0.002).count();
            // What it is worth: the body catches up with a step well over the ones before (a body that stops and starts
            // again slowly is a body that stopped, T09-882).
            let usual: Vec<f32> = before
                .clone()
                .map(|k| root[k])
                .filter(|m| *m > 0.002)
                .collect();
            let usual = usual.iter().sum::<f32>() / usual.len().max(1) as f32;
            let catches_up = root.get(f).copied().unwrap_or(0.0) > 1.5 * usual;
            if f - start >= 2 && moves(before) >= 2 && moves(after) >= 2 && catches_up {
                finds.push(Find {
                    frame: start,
                    what: What::RootHold,
                    step: root.get(f).copied().unwrap_or(0.0),
                    turn: 0.0,
                    bones: Vec::new(),
                });
            }
        } else {
            f += 1;
        }
    }
    finds.sort_by_key(|f| f.frame);
    finds
}

// ---- The walk of the characters (data and GPU gated) -------------------------------------------------------------

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ss2_game::play::PlayInput;
use ss2_sim::{EntityId, Record, RecordValue, Transform};
use ss2_vfs::{EntryKind, Vfs, VfsPath};

use super::fight_frames::Stage;
use crate::puppet_render::{self, PoolDraws};

const PUPPETS: &str = "content/serioussam2/databases/puppets";

/// Every `.ep` file of the character folders: `(folder, path)`.
fn kinds(vfs: &dyn Vfs) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let root = VfsPath::new(PUPPETS).unwrap();
    for dir in vfs.list(&root).unwrap_or_default() {
        if dir.kind != EntryKind::Dir {
            continue;
        }
        let folder = root.join(&dir.name).unwrap();
        for file in vfs.list(&folder).unwrap_or_default() {
            if file.kind == EntryKind::File && file.name.ends_with(".ep") {
                out.push((
                    dir.name.clone(),
                    format!("{}/{}", folder.as_str(), file.name),
                ));
            }
        }
    }
    out
}

/// What the app does each frame with its puppets (rebuild when the roster or the corpses change, then pose).
struct Walk {
    stage: Stage,
    built: Option<(u64, usize)>,
}

impl Walk {
    fn frame(&mut self, input: &PlayInput, dt: f32) {
        let stage = &mut self.stage;
        stage.session.update(input, dt);
        stage.time += dt;
        let alive = stage.session.gameplay().roster_serial();
        let corpses = stage.session.gameplay().corpses().count();
        if self.built != Some((alive, corpses)) {
            let (mut draws, puppet_draws, _) = puppet_render::rebuild(
                &mut stage.renderer,
                stage.game.vfs(),
                stage.session.gameplay(),
                &mut stage.cache,
                stage.uploaded.base_skinned.len(),
                stage.time,
            );
            let mut puppet_draws = puppet_draws;
            puppet_draws.carry_over(&stage.draws, stage.session.gameplay(), stage.time);
            let pool: &mut PoolDraws = &mut draws;
            pool.send(&mut stage.renderer).unwrap();
            stage.draws = puppet_draws;
            self.built = Some((alive, corpses));
        }
        puppet_render::pose(
            &mut stage.renderer,
            &mut stage.draws,
            &stage.cache,
            stage.session.gameplay(),
            &mut stage.anims.anims,
            stage.time,
        )
        .unwrap();
    }

    fn spawn(&mut self, id: u32, params: &str, at: Vec3) -> Option<EntityId> {
        let record = Record {
            placement: Some(Transform::from_translation([at.x, at.y, at.z])),
            ..Record::new(id, "SLeggedCharacterEntity")
        }
        .member("CEntity", "1", RecordValue::Int(id.into()))
        .member(
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::File(params.into()),
        )
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(60))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(60))
        .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
        let report = self.stage.session.gameplay_mut().spawn_records(&[record]);
        let entity = report.entities.first()?.1?;
        self.stage
            .session
            .resolve_enemy_attacks(self.stage.game.vfs());
        Some(entity)
    }

    /// The drawn frame of `id` now, and with it what the same state would have shown `back` seconds ago (`own`).
    fn sample(&self, id: EntityId, back: f32) -> Option<Sample> {
        let stage = &self.stage;
        let (transform, palette, clip, action, clock) =
            puppet_render::drawn_pose(&stage.draws, &stage.cache, id, stage.time)?;
        let fade = stage.session.gameplay().macro_blend_seconds(id);
        let clip_at =
            |time: f32| puppet_render::drawn_clip_pose(&stage.draws, &stage.cache, id, time, fade);
        let own = match (clip_at(stage.time - back), clip_at(stage.time)) {
            (Some(before), Some(now)) => before
                .iter()
                .zip(&now)
                .map(|(a, b)| {
                    let (a, b) = (BonePose::of(*a), BonePose::of(*b));
                    (a.place.distance(b.place), a.turn.angle_between(b.turn))
                })
                .collect(),
            _ => Vec::new(),
        };
        let intent = stage.session.gameplay().puppet(id).map_or_else(
            || "corpse".to_string(),
            |p| {
                format!(
                    "{:?}/c{}{}{}{}{}",
                    p.anim,
                    p.locomotion.class(),
                    if p.steer.stands() { "/stands" } else { "" },
                    if p.ground.in_fall_pose() { "/fall" } else { "" },
                    if p.on_arc { "/arc" } else { "" },
                    if p.locomotion.plays_once() {
                        "/once"
                    } else {
                        ""
                    }
                )
            },
        );
        Some(Sample {
            time: stage.time,
            bones: palette.iter().map(|m| BonePose::of(*m)).collect(),
            root: transform.w_axis.truncate(),
            label: format!(
                "{intent} {clip}{}",
                action.map_or(String::new(), |a| format!("+{a}"))
            ),
            clock,
            own,
        })
    }
}

/// Six kinds at a time, 12 m or so ahead of the player, side by side; the player shoots them one by one from the tenth
/// second. Returns, for each kind, the frames it was drawn in.
fn walk_batch(
    level: &str,
    batch: &[(String, String)],
    rate: u32,
) -> BTreeMap<String, (Vec<Sample>, Vec<String>)> {
    let Some(stage) = Stage::new_sized(level, (32, 32), |_| {}) else {
        return BTreeMap::new();
    };
    let mut walk = Walk { stage, built: None };
    let dt = 1.0 / rate as f32;
    let eye = walk.stage.session.camera().position;
    for _ in 0..rate {
        walk.frame(&PlayInput::default(), dt);
    }
    let (aim, _) = walk
        .stage
        .open_heading(0.0, 14.0, 400.0)
        .expect("an open heading");
    let flat = Vec3::new(aim.x, 0.0, aim.z).normalize();
    let side = flat.cross(Vec3::Y);
    let feet = walk.stage.session.feet();
    let mut ids = Vec::new();
    for (i, (_, path)) in batch.iter().enumerate() {
        let at = feet + flat * 16.0 + side * (i as f32 - batch.len() as f32 / 2.0) * 3.5;
        let id = walk.spawn(930_000 + i as u32, path, at);
        ids.push(id);
    }
    if let Ok(what) = std::env::var("SS2_POSES_KEYS") {
        // `clip:bone`: the keys of that bone in that clip of every kind of the batch.
        let (clip, bone) = what.split_once(':').unwrap_or((what.as_str(), ""));
        walk.frame(&PlayInput::default(), dt);
        for (i, id) in ids.iter().enumerate() {
            let Some(id) = id else { continue };
            for line in
                puppet_render::drawn_keys(&walk.stage.draws, &walk.stage.cache, *id, clip, bone)
            {
                eprintln!("KEYS {} {line}", batch[i].1);
            }
        }
        return BTreeMap::new();
    }
    if std::env::var_os("SS2_POSES_SEAMS").is_some() {
        walk.frame(&PlayInput::default(), dt);
        for (i, id) in ids.iter().enumerate() {
            let Some(id) = id else { continue };
            for (clip, f) in
                puppet_render::drawn_clip_facts(&walk.stage.draws, &walk.stage.cache, *id)
            {
                eprintln!(
                    "SEAM {} {clip} length {:.3} lastkey {:.3} seam {:.1} deg {:.3} m still-start {:.3} still-end {:.3} step {:.1} deg",
                    batch[i].1, f[0], f[1], f[2], f[3], f[4], f[5], f[6]
                );
            }
        }
        return BTreeMap::new();
    }
    let mut out: BTreeMap<String, (Vec<Sample>, Vec<String>)> = BTreeMap::new();
    let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let frames = (40.0 * rate as f32) as u32;
    let mut next_shot = 10.0;
    let jitter = std::env::var_os("SS2_POSES_JITTER").is_some();
    for f in 0..frames {
        walk.stage.session.set_vitals(1.0e6, 1.0e6);
        let t = f as f32 * dt;
        if t >= next_shot {
            let target = ids
                .iter()
                .flatten()
                .filter_map(|&id| walk.stage.session.gameplay().puppet(id))
                .min_by(|a, b| {
                    let d = |p: &ss2_game::entities::PuppetRuntime| (p.position - eye).length();
                    d(a).total_cmp(&d(b))
                })
                .map(|p| p.position + Vec3::Y * 1.1);
            if let Some(at) = target {
                let aim = at - walk.stage.session.camera().position;
                walk.stage.aim(aim);
                walk.stage.fire(3);
            }
            next_shot += 0.4;
        }
        // `SS2_POSES_JITTER=1`: no display is exact; frames of 0.9, 1.02 and 1.08 of the time in turns (15, 17 and 18 ms at 60).
        let step = if jitter {
            dt * [0.9, 1.02, 1.08][f as usize % 3]
        } else {
            dt
        };
        walk.frame(&PlayInput::default(), step);
        for (i, id) in ids.iter().enumerate() {
            let Some(id) = id else { continue };
            if let Some(sample) = walk.sample(*id, step) {
                let key = batch[i].1.clone();
                names.entry(key.clone()).or_insert_with(|| {
                    puppet_render::drawn_bone_names(&walk.stage.draws, &walk.stage.cache, *id)
                });
                out.entry(key).or_default().0.push(sample);
            }
        }
    }
    for (key, value) in &mut out {
        value.1 = names.remove(key).unwrap_or_default();
    }
    out
}

fn report(kind: &str, rate: u32, samples: &[Sample], names: &[String], text: &mut String) {
    // `SS2_POSES_DUMP=<folder>`: one line a frame (time, label, the root, how far the bones moved, how far the root).
    if let Some(folder) = std::env::var_os("SS2_POSES_DUMP") {
        let mut csv = String::new();
        for (f, s) in samples.iter().enumerate() {
            let moved: f32 = if f == 0 {
                0.0
            } else {
                s.bones
                    .iter()
                    .zip(&samples[f - 1].bones)
                    .map(|(a, b)| a.place.distance(b.place))
                    .sum()
            };
            let root = if f == 0 {
                0.0
            } else {
                s.root.distance(samples[f - 1].root)
            };
            // The bone that moved most this frame, and how far (metres and degrees).
            let top = if f == 0 {
                String::new()
            } else {
                let best = s
                    .bones
                    .iter()
                    .zip(&samples[f - 1].bones)
                    .enumerate()
                    .map(|(i, (a, b))| {
                        (
                            i,
                            a.place.distance(b.place),
                            a.turn.angle_between(b.turn).to_degrees(),
                        )
                    })
                    .max_by(|x, y| (x.1 + x.2 * 0.01).total_cmp(&(y.1 + y.2 * 0.01)));
                best.map_or(String::new(), |(i, m, d)| {
                    format!(
                        "{}:{m:.3}m:{d:.0}deg",
                        names.get(i).map_or("?", String::as_str)
                    )
                })
            };
            // How far the clip itself moves the bones over this step (`own`), and how far the state of this frame puts them
            // from where the last frame had them (the break between two states: nonzero is a restart or a lost mix).
            let own_moved: f32 = s.own.iter().map(|o| o.0).sum();
            let _ = writeln!(
                csv,
                "{f},{:.4},{},{:.3},{:.3},{:.3},{moved:.4},{root:.4},{:.4},{top},{own_moved:.4}",
                s.time, s.label, s.root.x, s.root.y, s.root.z, s.clock
            );
        }
        let name = kind.rsplit('/').next().unwrap_or(kind);
        // `SS2_POSES_TRACE=Bone,Bone`: the place of those bones in every frame, as drawn and the step the clip itself makes.
        if let Ok(wanted) = std::env::var("SS2_POSES_TRACE") {
            let mut trace = String::new();
            for (f, s) in samples.iter().enumerate() {
                for bone in wanted.split(',') {
                    let Some(i) = names.iter().position(|n| n == bone) else {
                        continue;
                    };
                    if let Some(b) = s.bones.get(i) {
                        let own = s.own.get(i).map_or(0.0, |o| o.0);
                        let _ = writeln!(
                            trace,
                            "{f},{:.4},{bone},{:.4},{:.4},{:.4},{own:.4},{}",
                            s.time, b.place.x, b.place.y, b.place.z, s.label
                        );
                    }
                }
            }
            let _ = std::fs::write(
                std::path::Path::new(&folder).join(format!("{name}_{rate}_trace.csv")),
                trace,
            );
        }
        let _ = std::fs::write(
            std::path::Path::new(&folder).join(format!("{name}_{rate}.csv")),
            csv,
        );
    }
    let finds = scan(samples);
    let count = |w: What| finds.iter().filter(|f| f.what == w).count();
    let _ = writeln!(
        text,
        "POSE {kind} {rate} frames {} jerk {} there {} hold {} roothold {} swing {}",
        samples.len(),
        count(What::Jerk),
        count(What::There),
        count(What::Hold),
        count(What::RootHold),
        count(What::Swing)
    );
    let mut worst: Vec<&Find> = finds.iter().filter(|f| f.what != What::Swing).collect();
    worst.sort_by(|a, b| (b.step + b.turn).total_cmp(&(a.step + a.turn)));
    for f in worst.iter().take(8) {
        let s = &samples[f.frame];
        let bones: Vec<&str> = f
            .bones
            .iter()
            .take(4)
            .map(|&b| names.get(b).map_or("?", String::as_str))
            .collect();
        let _ = writeln!(
            text,
            "POSE find {kind} {rate} t={:.3} {:?} step {:.3} m turn {:.0} deg [{}] now {} before {}",
            s.time,
            f.what,
            f.step,
            f.turn.to_degrees(),
            bones.join(","),
            s.label,
            samples[f.frame.saturating_sub(1)].label
        );
    }
}

/// `SS2_POSES=1`: every character kind through the scene, at the rates of `SS2_POSES_RATES` (default 60,144).
/// `SS2_POSES_ONLY`: only the kinds whose path holds one of these words; `SS2_POSES_LEVEL`: the level (`1_1_jungle`);
/// `SS2_POSES_OUT`: a file for the text.
#[test]
fn the_pose_scan() {
    if std::env::var_os("SS2_POSES").is_none() {
        return;
    }
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let game = super::GameData::open(&super::data_dir(None).unwrap()).unwrap();
    let only: Vec<String> = std::env::var("SS2_POSES_ONLY")
        .map(|v| v.split(',').map(|w| w.trim().to_lowercase()).collect())
        .unwrap_or_default();
    let all: Vec<(String, String)> = kinds(game.vfs())
        .into_iter()
        .filter(|(_, p)| only.is_empty() || only.iter().any(|w| p.contains(w.as_str())))
        .collect();
    let level = std::env::var("SS2_POSES_LEVEL").unwrap_or_else(|_| "1_1_jungle".into());
    let rates: Vec<u32> = std::env::var("SS2_POSES_RATES")
        .unwrap_or_else(|_| "60,144".into())
        .split(',')
        .filter_map(|r| r.trim().parse().ok())
        .collect();
    let mut text = String::new();
    for batch in all.chunks(6) {
        for &rate in &rates {
            for (key, (samples, names)) in walk_batch(&level, batch, rate) {
                report(&key, rate, &samples, &names, &mut text);
            }
        }
        if let Some(file) = std::env::var_os("SS2_POSES_OUT") {
            std::fs::write(file, &text).unwrap();
        }
    }
    eprintln!("{text}");
}

/// `SS2_POSES_WEAPONS=1`: every weapon in the hand, through what the game does with it (comes up, rests, fires, rests,
/// goes bored, reloads, is put down), at the rates of `SS2_POSES_RATES`; the pose is each bone's place in the weapon's own
/// space, so a step is what the player sees of the gun.
#[test]
fn the_weapon_scan() {
    use ss2_game::weapon_state::WeaponState;

    if std::env::var_os("SS2_POSES_WEAPONS").is_none() {
        return;
    }
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let game = super::GameData::open(&super::data_dir(None).unwrap()).unwrap();
    let mut renderer = ss2_render::Renderer::new_offscreen((16, 16)).unwrap();
    let rates: Vec<u32> = std::env::var("SS2_POSES_RATES")
        .unwrap_or_else(|_| "60,144".into())
        .split(',')
        .filter_map(|r| r.trim().parse().ok())
        .collect();
    let mut text = String::new();
    for index in 0..40_u16 {
        let Some(base) = crate::viewmodel::load_weapon_viewmodel(&mut renderer, game.vfs(), index)
        else {
            continue;
        };
        for &rate in &rates {
            let mut model = base.clone();
            let dt = 1.0 / rate as f32;
            let mut samples = Vec::new();
            let mut time = 0.0_f32;
            let mut label = String::new();
            // (seconds, what happens at its start)
            let script: [(f32, &str); 8] = [
                (0.0, "up"),
                (1.5, "rest"),
                (3.0, "fire"),
                (3.6, "rest"),
                (5.0, "fire"),
                (5.6, "rest"),
                (7.0, "reload"),
                (9.5, "down"),
            ];
            let mut next = 0;
            while time < 11.0 {
                if next < script.len() && time >= script[next].0 {
                    label = script[next].1.to_string();
                    match script[next].1 {
                        "up" => model.set_state(WeaponState::BringingUp, 0.0, time),
                        "rest" => model.set_state(WeaponState::Idle, 0.0, time),
                        "fire" => {
                            model.set_state(WeaponState::Recoil, 0.0, time);
                            model.note_fired(time, 0.5);
                        }
                        "reload" => model.set_state(WeaponState::Reload, 0.0, time),
                        _ => model.set_state(WeaponState::PuttingDown, 0.0, time),
                    }
                    next += 1;
                }
                let palette = model.drawn_palette(time);
                samples.push(Sample {
                    time,
                    bones: palette.iter().map(|m| BonePose::of(*m)).collect(),
                    root: Vec3::ZERO,
                    label: label.clone(),
                    clock: 0.0,
                    own: Vec::new(),
                });
                time += dt;
            }
            report(
                &format!("weapon{index}"),
                rate,
                &samples,
                &model.drawn_bones(),
                &mut text,
            );
        }
    }
    eprintln!("{text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bone(x: f32) -> BonePose {
        BonePose {
            place: Vec3::new(x, 0.0, 0.0),
            turn: Quat::IDENTITY,
        }
    }

    fn run(path: impl Fn(usize) -> Vec<f32>, frames: usize) -> Vec<Sample> {
        (0..frames)
            .map(|f| Sample {
                time: f as f32 / 60.0,
                bones: path(f).into_iter().map(bone).collect(),
                root: Vec3::ZERO,
                label: String::new(),
                clock: 0.0,
                own: Vec::new(),
            })
            .collect()
    }

    #[test]
    fn a_quick_stroke_of_the_clip_is_a_swing_and_a_jump_the_clip_does_not_make_is_a_jerk() {
        // T09-882: a bone moves 0.02 a frame and for two frames 0.3 (a stroke of the file, as at a key at 60 frames).
        let path = |f: usize| {
            let strokes = (f.saturating_sub(20).min(2)) as f32 * 0.28;
            vec![f as f32 * 0.02 + strokes]
        };
        let mut stroke = run(path, 40);
        // The clip itself moved the bone by the step when asked one frame before: what the frame shows is its own.
        for f in 1..stroke.len() {
            let step = stroke[f].bones[0]
                .place
                .distance(stroke[f - 1].bones[0].place);
            stroke[f].own = vec![(step, 0.0)];
        }
        let finds = scan(&stroke);
        assert!(!finds.is_empty());
        assert!(finds.iter().all(|f| f.what == What::Swing), "{finds:?}");
        // The same steps, but the state of the frame puts the bone where the last frame had it already (one the clip
        // would not have moved: a clip that started over, a fade that was lost): that one is ours.
        let mut ours = run(path, 40);
        for sample in ours.iter_mut().skip(1) {
            sample.own = vec![(0.0, 0.0)];
        }
        let finds = scan(&ours);
        assert!(finds.iter().any(|f| f.what == What::Jerk), "{finds:?}");
    }

    #[test]
    fn a_root_that_stands_and_then_catches_up_is_a_find_and_one_that_stops_and_starts_slowly_is_not()
     {
        // T09-882: a walk of 0.05 a frame that stands for two frames and then goes 0.15 in one.
        let walk = |step: &dyn Fn(usize) -> f32| {
            let mut x = 0.0;
            let mut xs = Vec::new();
            for f in 0..40 {
                x += step(f);
                xs.push(x);
            }
            let mut samples = run(|f| vec![xs[f]], 40);
            for s in &mut samples {
                s.root = Vec3::new(s.bones[0].place.x, 0.0, 0.0);
            }
            samples
        };
        let tick = walk(&|f| {
            if (20..22).contains(&f) {
                0.0
            } else if f == 22 {
                0.15
            } else {
                0.05
            }
        });
        assert!(scan(&tick).iter().any(|f| f.what == What::RootHold));
        // The same stop, but it starts again at the pace it had.
        let slow = walk(&|f| if (20..24).contains(&f) { 0.0 } else { 0.05 });
        assert!(scan(&slow).iter().all(|f| f.what != What::RootHold));
    }

    #[test]
    fn a_bone_that_moves_evenly_is_no_find_and_one_that_jumps_is() {
        let even = run(|f| vec![f as f32 * 0.02, 1.0], 40);
        assert!(scan(&even).is_empty());
        let jump = run(
            |f| vec![f as f32 * 0.02 + if f >= 20 { 0.5 } else { 0.0 }, 1.0],
            40,
        );
        let finds = scan(&jump);
        assert_eq!(finds.len(), 1, "{finds:?}");
        assert_eq!((finds[0].frame, finds[0].what), (20, What::Jerk));
        assert!(finds[0].step > 0.45);
    }

    #[test]
    fn a_bone_that_is_elsewhere_for_a_frame_goes_there_and_back() {
        let blip = run(
            |f| vec![f as f32 * 0.01 + if f == 20 { 0.4 } else { 0.0 }],
            40,
        );
        let finds = scan(&blip);
        assert!(
            finds.iter().any(|f| f.frame == 20 && f.what == What::There),
            "{finds:?}"
        );
    }

    #[test]
    fn a_fast_but_even_swing_is_no_jerk() {
        // 0.2 m a frame the whole time: a blow, not a jerk.
        let swing = run(|f| vec![f as f32 * 0.2], 40);
        assert!(scan(&swing).is_empty());
    }

    #[test]
    fn a_body_that_holds_still_for_frames_in_a_movement_is_a_hold() {
        // Moves, stops for four frames, moves again: an animation that runs slower than the frames.
        let held = run(
            |f| {
                let g = if f < 20 {
                    f
                } else if f < 24 {
                    20
                } else {
                    f
                };
                vec![g as f32 * 0.03]
            },
            50,
        );
        let finds = scan(&held);
        assert!(
            finds.iter().any(|f| f.what == What::Hold && f.frame == 21),
            "{finds:?}"
        );
        // Standing still all the time is not.
        let idle = run(|_| vec![0.0], 50);
        assert!(scan(&idle).is_empty());
    }
}
