//! Data-gated (skips without `SS2_DATA_DIR`): the sizes of the puppets placed in every retail
//! level (roadmap T09-147), the spawners' templates among them (most enemies of a level are
//! copies of one).
//!
//! Every placed puppet is spawned and equipped as the game does it (a template with its spawner
//! link taken off, so that it stands up as its copies will). Its **drawn** height is the highest
//! vertex of its model, posed by its idle animation and taken through the matrix the app draws
//! it with (`PuppetRuntime::world_from_model`). Checked for every one: the drawn model, the
//! collision hull and the volumes a shot meets are the file's own, all at the one stretch.
//! Reported, with `--nocapture`: the distribution of stretches, and how the drawn height of each
//! kind compares with the height of what a shot meets and of the collision hull; the kinds that
//! differ by more than the tolerance are listed, with the levels they stand in and whether the
//! bones drive their hulls (`BONES`, T09-440: shots meet those hulls where the idle clip puts
//! their bones, the way the app feeds them from the pose it draws).

use std::collections::BTreeMap;

use ss2_core::math::Vec3;
use ss2_game::entities::{GameplayWorld, PuppetRuntime};
use ss2_game::hull::{Hull, Primitive};
use ss2_sim::{MemberKey, Record, RecordValue};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, load_standalone_model};

/// How far the drawn top of a model and the top of what a shot meets may differ and still count
/// as agreeing (the hulls are simple solids round a body in one pose: horns, antennae, raised
/// arms and wings stick out of them).
const TOLERANCE: f32 = 0.30;

/// A parameter file's model, read once: the vertices of its idle pose (model space) and its
/// unscaled hull.
struct Kind {
    vertices: Vec<Vec3>,
    hull: Hull,
    hull_read: bool,
    /// The lowest and highest point of the model's primitive hulls, unscaled; zeros without.
    met: (f32, f32),
    /// `pbp_bBonesMoveHulls`: the bones drive the hulls (`met` is measured with the idle pose).
    bones_move_hulls: bool,
    /// The parts of its hulls the idle pose moves (T09-440), for a kind whose bones drive them.
    idle_parts: Vec<ss2_game::model_clips::MovedPart>,
}

/// Whether the parameter file at `params` has `pbp_bBonesMoveHulls` set.
fn bones_move_hulls(vfs: &dyn Vfs, params: &str) -> bool {
    let Some(bytes) = VfsPath::new(params).ok().and_then(|p| vfs.read(&p).ok()) else {
        return false;
    };
    let Ok(params) = ss2_format_ep::EntityParams::from_bytes(&bytes) else {
        return false;
    };
    ss2_game::weapon_data::nth_member(&params.root, "SPuppetParams", 1)
        .and_then(ss2_format_ep::ParamValue::as_object)
        .and_then(|body| body.get("SPuppetBodyParams", "pbp_bBonesMoveHulls"))
        .and_then(ss2_format_ep::ParamValue::as_i64)
        .is_some_and(|v| v != 0)
}

fn kind(vfs: &dyn Vfs, params: &str) -> Option<Kind> {
    let model = ss2_game::model_clips::puppet_model_path(vfs, params)?;
    let path = VfsPath::new(&model).ok()?;
    let skinned = load_standalone_model(vfs, &path, &LoadOptions::default())
        .ok()?
        .skinned?;
    let palette = skinned.palette_of(&skinned.default_player(), 0.0);
    let mut vertices = Vec::new();
    for part in &skinned.parts {
        for i in 0..part.mesh.vertices.len() {
            vertices.push(part.mesh.skinned_position(i, &palette)?);
        }
    }
    let read = |f: &str| vfs.read(&VfsPath::new(f).ok()?).ok();
    let bytes = vfs.read(&path).ok()?;
    let hull = Hull::from_model(&bytes, &read);
    let mut solids = ss2_game::hull::primitives_from_model(&bytes, &read);
    let bones_move_hulls = bones_move_hulls(vfs, params);
    let mut idle_parts = Vec::new();
    if bones_move_hulls {
        // T09-440: a shot meets these hulls where the idle clip puts their bones.
        let mut parts: Vec<u64> = solids.iter().map(|p| p.part).filter(|&p| p != 0).collect();
        parts.sort_unstable();
        parts.dedup();
        idle_parts = ss2_game::puppet_body::drawn_parts(&skinned.skeleton, &palette, &parts);
        for solid in &mut solids {
            *solid = ss2_game::puppet_body::posed_primitive(solid, &idle_parts);
        }
    }
    let met = met_extent(&solids);
    (!vertices.is_empty()).then(|| Kind {
        vertices,
        hull: hull.unwrap_or(Hull::STAND_IN),
        hull_read: hull.is_some(),
        met,
        bones_move_hulls,
        idle_parts,
    })
}

/// The lowest and highest point of upright primitive hulls as a shot meets them (a box turned
/// about the vertical axis keeps its height; a tilted capsule's spheres reach its ends).
fn met_extent(solids: &[Primitive]) -> (f32, f32) {
    if solids.is_empty() {
        return (0.0, 0.0);
    }
    solids.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
        let [a, b, c] = p.size;
        let half = match p.kind {
            0 => a * 0.5,
            1 => [a, b, c]
                .iter()
                .zip(p.axes)
                .map(|(s, axis)| s * 0.5 * axis.y.abs())
                .sum(),
            _ => {
                let radius = a * 0.5;
                let straight = (b * 0.5 - radius).max(0.0);
                straight * p.axes[1].y.abs() + radius
            }
        };
        (lo.min(p.centre.y - half), hi.max(p.centre.y + half))
    })
}

/// The lowest and highest of the drawn vertices along the puppet's own up axis, from its feet.
fn drawn_extent(puppet: &PuppetRuntime, kind: &Kind) -> (f32, f32) {
    let matrix = puppet.world_from_model();
    let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
    let up = rotation * Vec3::Y;
    kind.vertices
        .iter()
        .map(|v| (matrix.transform_point3(*v) - puppet.position).dot(up))
        .fold((f32::MAX, f32::MIN), |(lo, hi), h| (lo.min(h), hi.max(h)))
}

fn short(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// One parameter file at one stretch: what the report lists.
struct Row {
    placed: usize,
    drawn: (f32, f32),
    met: (f32, f32),
    hull: (f32, f32),
    /// The levels it is placed in.
    levels: std::collections::BTreeSet<String>,
}

/// The puppet records of a level, each made to stand up: without the spawner link and the
/// multi-spawner flag that keep a template dormant, and with health.
fn puppets_of(records: &[Record]) -> Vec<Record> {
    records
        .iter()
        .filter(|r| {
            r.find(&MemberKey::named("SPuppetEntity", "en_slHealth"))
                .is_some()
        })
        .map(|r| {
            let mut r = r.clone();
            r.parent = None;
            r.members.retain(|m| {
                !(m.owner == "SPuppetEntity"
                    && ["30", "40", "en_slHealth"].contains(&m.name.as_str()))
            });
            r.member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
        })
        .collect()
}

/// Count the stretches other than 1 stored in records of any class, by class and member.
fn other_stretches(records: &[Record], out: &mut BTreeMap<String, (usize, f32, f32)>) {
    for r in records {
        for m in &r.members {
            if !m.name.contains("Stretch") || m.owner == "SPuppetEntity" {
                continue;
            }
            let RecordValue::Float(v) = m.value else {
                continue;
            };
            let v = v as f32;
            if (v - 1.0).abs() < 1e-4 {
                continue;
            }
            let e = out
                .entry(format!("{} {}.{}", r.class, m.owner, m.name))
                .or_insert((0, v, v));
            *e = (e.0 + 1, e.1.min(v), e.2.max(v));
        }
    }
}

#[test]
fn every_placed_puppet_is_drawn_at_the_size_of_its_hull() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let mut kinds: BTreeMap<String, Option<Kind>> = BTreeMap::new();
    // By parameter file and stretch (in thousandths).
    let mut rows: BTreeMap<(String, i64), Row> = BTreeMap::new();
    let mut stretches: BTreeMap<i64, usize> = BTreeMap::new();
    let mut placed_own: BTreeMap<i64, usize> = BTreeMap::new();
    let mut others = BTreeMap::new();
    let (mut levels_with, mut puppets, mut drawn, mut not_drawn) = (0, 0, 0, BTreeMap::new());
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        other_stretches(&records, &mut others);
        let mut world = GameplayWorld::new();
        world.spawn_records(&puppets_of(&records));
        world.resolve_enemy_attacks(&vfs, &ss2_game::ai::AiProfile::default());
        levels_with += usize::from(world.puppet_count() > 0);
        for puppet in world.alive_puppets() {
            puppets += 1;
            let s = puppet.puppet_stretch();
            let key = (f64::from(s) * 1000.0).round() as i64;
            *stretches.entry(key).or_default() += 1;
            *placed_own
                .entry((f64::from(puppet.stretch) * 1000.0).round() as i64)
                .or_default() += 1;
            let Some(params) = puppet.params_path.as_deref() else {
                *not_drawn
                    .entry("no parameter file".to_string())
                    .or_insert(0) += 1;
                continue;
            };
            let Some(kind) = kinds
                .entry(params.to_string())
                .or_insert_with(|| kind(&vfs, params))
                .as_ref()
            else {
                *not_drawn.entry(short(params).to_string()).or_insert(0) += 1;
                continue;
            };
            drawn += 1;
            // A kind whose bones drive its hulls is met where its idle clip draws it.
            let posed;
            let puppet = if kind.idle_parts.is_empty() {
                puppet
            } else {
                let mut copy = puppet.clone();
                copy.drawn_parts = kind.idle_parts.clone();
                posed = copy;
                &posed
            };
            let (low, high) = drawn_extent(puppet, kind);
            // The hull the puppet collides with is the file's hull at the very stretch the model
            // is drawn at.
            let slack = 1e-3 * s.max(1.0);
            assert!(
                (puppet.hull.top - kind.hull.top * s).abs() < slack
                    && (puppet.hull.radius - kind.hull.radius * s).abs() < slack,
                "{params}: hull {:?}, the file's {:?} at stretch {s}",
                puppet.hull,
                kind.hull
            );
            let model_top = kind.vertices.iter().fold(f32::MIN, |a, v| a.max(v.y));
            assert!(
                (high - model_top * s).abs() < slack + 1e-3 * high.abs(),
                "{params}: drawn {high}, the model's {model_top} at stretch {s}"
            );
            // And so is what a shot meets (a tilted placement turns it: only upright ones are
            // compared).
            let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
            let upright = (rotation * Vec3::Y).y > 0.999_999;
            let met = puppet.hit_extent();
            if upright && kind.met != (0.0, 0.0) {
                assert!(
                    (met.1 - kind.met.1 * s).abs() < slack + 1e-3 * met.1.abs(),
                    "{params}: a shot meets up to {}, the file's {} at stretch {s}",
                    met.1,
                    kind.met.1
                );
            }
            if upright {
                let row = rows.entry((params.to_string(), key)).or_insert(Row {
                    placed: 0,
                    drawn: (low, high),
                    met,
                    hull: (puppet.hull.bottom, puppet.hull.top),
                    levels: std::collections::BTreeSet::new(),
                });
                row.placed += 1;
                row.levels.insert(level.name.clone());
            }
        }
    }
    eprintln!("{puppets} placed puppets in {levels_with} levels; {drawn} with a drawn model");
    eprintln!("not drawn (no skinned model): {not_drawn:?}");
    eprintln!("\nstretch (file x placed): puppets");
    for (s, n) in &stretches {
        eprintln!("{:>8.3}: {n}", *s as f64 / 1000.0);
    }
    eprintln!("the placed records' own en_fStretch (thousandths: puppets): {placed_own:?}");
    let bands = [0.0, 0.75, 0.999, 1.001, 1.5, 2.5, 5.0, 10.0, 1000.0];
    for w in bands.windows(2) {
        let n: usize = stretches
            .iter()
            .filter(|(s, _)| {
                let v = **s as f64 / 1000.0;
                v >= w[0] && v < w[1]
            })
            .map(|(_, n)| n)
            .sum();
        eprintln!("band [{}, {}): {n}", w[0], w[1]);
    }
    eprintln!(
        "\n{:<40} {:>7} {:>6} {:>15} {:>15} {:>15} {:>6} {:>6}",
        "file", "stretch", "placed", "drawn y", "shot meets y", "hull y", "d/met", "d/hull"
    );
    let (mut agree, mut agree_hull, mut listed) = (0, 0, 0);
    // The kinds whose bones drive their hulls: shots meet them at rest, so they are left out of
    // the count the gate below makes (T09-153).
    let (mut bone_driven, mut bone_driven_agree) = (0, 0);
    let (mut outliers, mut unread) = (Vec::new(), Vec::new());
    for ((params, key), row) in &rows {
        let ratio = row.drawn.1 / row.met.1;
        let of_hull = row.drawn.1 / row.hull.1;
        let line = format!(
            "{:<40} {:>7.3} {:>6} {:>6.2}..{:>7.2} {:>6.2}..{:>7.2} {:>6.2}..{:>7.2} {:>6.2} {:>6.2}",
            short(params),
            *key as f64 / 1000.0,
            row.placed,
            row.drawn.0,
            row.drawn.1,
            row.met.0,
            row.met.1,
            row.hull.0,
            row.hull.1,
            ratio,
            of_hull
        ) + &format!(
            "{} {}",
            if kinds[params].as_ref().is_some_and(|k| k.bones_move_hulls) {
                "BONES"
            } else {
                ""
            },
            row.levels.iter().cloned().collect::<Vec<_>>().join(",")
        );
        eprintln!("{line}");
        listed += row.placed;
        if !kinds[params].as_ref().is_some_and(|k| k.hull_read) {
            unread.push(line.clone());
        }
        if (of_hull - 1.0).abs() <= TOLERANCE {
            agree_hull += row.placed;
        }
        let driven = kinds[params].as_ref().is_some_and(|k| k.bones_move_hulls);
        if driven {
            bone_driven += row.placed;
        }
        if (ratio - 1.0).abs() <= TOLERANCE {
            agree += row.placed;
            if driven {
                bone_driven_agree += row.placed;
            }
        } else {
            outliers.push(line);
        }
    }
    eprintln!(
        "\nof {listed} upright puppets, drawn top within {:.0}% of the top of what a shot meets: \
         {agree}; of the collision hull's top: {agree_hull}",
        TOLERANCE * 100.0
    );
    eprintln!("outside (what a shot meets):");
    for line in &outliers {
        eprintln!("  {line}");
    }
    eprintln!("without a readable hull (the stand-in, scaled): {unread:?}");
    eprintln!("\nstretches other than 1 stored by other records (count, least, most):");
    for (k, v) in &others {
        eprintln!("  {k}: {v:?}");
    }
    assert!(puppets > 2000, "{puppets}");
    eprintln!(
        "of those, {bone_driven} are kinds whose bones drive their hulls (`pbp_bBonesMoveHulls`, \
         measured in the idle pose: T09-440), {bone_driven_agree} of them agree"
    );
    let (fixed, fixed_agree) = (listed - bone_driven, agree - bone_driven_agree);
    assert!(
        fixed_agree * 100 > fixed * 80,
        "most puppets' drawn height agrees with what a shot meets: {fixed_agree} of {fixed} \
         (without the bone-driven kinds)"
    );
}
