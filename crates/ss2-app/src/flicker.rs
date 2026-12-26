//! A diagnostic (T04-158, `docs/SCENARIOS.md` "Flicker and popping"): a level screenshot that is a walk. With
//! `SS2_SHOT_FLICKER=<folder>` added to `--level NAME --screenshot OUT`, the shot does not take one picture: at several places
//! of the level (its start and each chapter's place, at eye height, each looked at from three headings) it draws
//!
//! * **standing still**: six frames, time stopped, the camera shifted by a hair (0.4 mm, 0.01 degrees), to find surfaces that
//!   fight for a pixel or an order that is not settled;
//! * **walking**: up to 200 frames along up to 6 m of the heading (3 cm a frame), time stopped, to find things that appear,
//!   vanish or change their level of detail;
//! * **turning**: 200 frames of a 30 degree turn, time stopped, to find what the frustum or a cull box takes away too soon;
//! * **time running**: 120 frames (2 s) with the camera still, to find what blinks.
//!
//! Each frame is drawn as the game draws one: the fog and blooms of the eye's place, the particles and the shadows
//! built for the camera. The pictures are judged by `flicker_scan` and every spot is printed as a `FLICK` line with
//! the world place the spot's centre looks at; the worst of each run are written to the folder as a strip of three frames
//! and their difference. It does nothing unless asked, needs no window and prints and writes game pictures: keep both out of the
//! repository.

use std::collections::BTreeMap;
use std::path::Path;

use ss2_core::math::{Quat, Vec3};
use ss2_game::entities::GameplayWorld;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_render::Renderer;
use ss2_render_api::{Camera, Projection};
use ss2_sim::EntityId;
use ss2_vfs::Vfs;
use ss2_world::scene::LevelScene;

use crate::blob_shadow::{BlobShadows, Caster, Character, Outlines};
use crate::flicker_scan::{Blocks, Cell, Grey, Kind, MOVING_BLOCK, STILL_BLOCK, Spot};
use crate::outline_shadow::Pose;
use crate::particles_view::LevelParticles;

/// Frames of each run.
const STILL_FRAMES: usize = 6;
const WALK_MAX_FRAMES: usize = 200;
const TURN_FRAMES: usize = 200;
const TIME_FRAMES: usize = 120;
/// How far a frame of the walk goes and the longest walk. The frames are closer than a player's (3 cm, not 8 to 20): a thing
/// that moves across the picture then changes a block a little in each of several frames, and only a thing that appears or
/// goes in one frame changes it at once.
const WALK_STEP: f32 = 0.03;
const WALK_LENGTH: f32 = 6.0;
/// The turn, in degrees, over [`TURN_FRAMES`] (0.15 degrees a frame).
const TURN_DEGREES: f32 = 30.0;
/// The hair of the still frames: metres and degrees.
const HAIR: [(f32, f32, f32, f32); STILL_FRAMES] = [
    (0.0, 0.0, 0.0, 0.0),
    (0.0004, 0.0, 0.0, 0.01),
    (0.0, 0.0004, 0.0, -0.01),
    (0.0, 0.0, 0.0004, 0.005),
    (-0.0004, 0.0001, 0.0, 0.0),
    (0.0001, -0.0004, -0.0004, -0.005),
];

/// What the tool draws a level with: everything `take_level_screenshot` has set up.
pub(crate) struct Rig<'a> {
    pub(crate) renderer: &'a mut Renderer,
    pub(crate) scene: &'a LevelScene,
    pub(crate) gameplay: &'a mut GameplayWorld,
    pub(crate) particles: Option<&'a mut LevelParticles>,
    pub(crate) vfs: &'a dyn Vfs,
    pub(crate) item_groups: &'a BTreeMap<EntityId, usize>,
    pub(crate) casters: &'a [Caster],
    pub(crate) poses: &'a BTreeMap<EntityId, Pose>,
    pub(crate) size: (u32, u32),
}

/// A place and a heading to look from.
struct View {
    name: String,
    eye: Vec3,
    yaw: f32,
}

/// The places the tool stands at: the level's start, then up to `most - 1` of its chapters' places spread along the chain, each
/// at least 15 m from the ones before.
fn places(rig: &mut Rig<'_>, most: usize) -> Vec<(String, Vec3, f32)> {
    let start = rig.scene.start();
    let mut out = vec![("start".to_owned(), start.position, start.yaw)];
    let chain = rig.gameplay.chapter_chain();
    let mut found = Vec::new();
    for id in chain {
        let name = rig.gameplay.entity_name(id).unwrap_or("chapter").to_owned();
        if rig.gameplay.set_start_chapter(id)
            && let Some(p) = rig.gameplay.current_chapter_placement()
        {
            found.push((name, p.position, p.yaw));
        }
    }
    let wanted = most.saturating_sub(1);
    for k in 0..wanted {
        if found.is_empty() {
            break;
        }
        // Spread over the chain: the k-th of `wanted` slices, from its middle.
        let i = ((2 * k + 1) * found.len() / (2 * wanted)).min(found.len() - 1);
        let (name, position, yaw) = found[i].clone();
        if out.iter().all(|(_, p, _)| p.distance(position) > 15.0) {
            out.push((name, position, yaw));
        }
    }
    out
}

fn camera_at(base: &Camera, eye: Vec3, yaw: f32) -> Camera {
    Camera {
        position: eye,
        rotation: Quat::from_rotation_y(yaw),
        ..*base
    }
}

/// What draws one frame.
struct Stage {
    physics: ss2_physics::query::QueryWorld,
    shadows: BlobShadows,
    aspect: f32,
}

impl Stage {
    /// One frame as the game draws it: `step` is the time that passes first (0 for a frame with time stopped).
    fn frame(
        &mut self,
        rig: &mut Rig<'_>,
        camera: &Camera,
        time: f64,
        step: f32,
    ) -> Result<Vec<u8>, String> {
        let scene = rig.scene;
        rig.renderer
            .set_fog(scene.fog_at(camera.position))
            .map_err(|e| e.to_string())?;
        rig.renderer
            .set_blooms(&scene.blooms_at(camera.position))
            .map_err(|e| e.to_string())?;
        rig.renderer.set_animation_time(time);
        if let Some(particles) = rig.particles.as_deref_mut() {
            if step > 0.0 {
                particles.update(rig.gameplay, step, camera.position);
            }
            let ground = crate::blob_shadow::ground_in(&self.physics);
            let poses = rig.poses;
            let pose = |who| match who {
                Character::Puppet(id) => poses.get(&id).cloned(),
                Character::Player(_) => None,
            };
            let outlines = crate::outline_shadow::style(
                ss2_render_api::quality::ShadowQuality::Medium,
            )
            .map(|style| Outlines {
                style,
                world: &self.physics,
                pose: &pose,
            });
            let runs = self.shadows.runs(
                rig.renderer,
                rig.casters,
                (&ground, 0),
                camera,
                self.aspect,
                outlines.as_ref(),
            );
            particles.set_shadows(runs);
            particles.draw(rig.renderer, Some(rig.vfs), camera, rig.item_groups);
        }
        let image = rig
            .renderer
            .render_world_to_image(camera, None, crate::level_session::SKY)
            .map_err(|e| e.to_string())?;
        Ok(image.pixels)
    }
}

/// One run of frames of one view: the pictures and the cameras they were drawn from.
struct Run {
    pictures: Vec<Vec<u8>>,
    cameras: Vec<Camera>,
}

fn grey_of(run: &Run, size: (u32, u32)) -> Vec<Grey> {
    run.pictures
        .iter()
        .map(|p| Grey::of_rgba(size.0 as usize, size.1 as usize, p))
        .collect()
}

/// The ray through pixel (`x`, `y`) of a picture of `camera`.
fn pixel_ray(camera: &Camera, size: (u32, u32), x: f32, y: f32) -> Option<Ray> {
    let Projection::Perspective { fov_y, .. } = camera.projection else {
        return None;
    };
    let aspect = size.0 as f32 / size.1 as f32;
    let t = (fov_y / 2.0).tan();
    let nx = (x / size.0 as f32) * 2.0 - 1.0;
    let ny = 1.0 - (y / size.1 as f32) * 2.0;
    let dir = camera.rotation * Vec3::new(nx * t * aspect, ny * t, -1.0);
    Ray::new(camera.position, dir)
}

/// What the centre of `spot` looks at in `camera`'s picture: how far, where, and which placements' boxes hold that point.
fn what_is_there(
    stage: &Stage,
    scene: &LevelScene,
    camera: &Camera,
    size: (u32, u32),
    spot: &Spot,
) -> String {
    let (x0, y0, x1, y1) = spot.rect;
    let Some(ray) = pixel_ray(camera, size, (x0 + x1) as f32 / 2.0, (y0 + y1) as f32 / 2.0) else {
        return "no ray".into();
    };
    let Some(hit) = stage.physics.raycast(&ray, 2000.0, &QueryFilter::default()) else {
        return "looks at nothing solid".into();
    };
    let p = hit.point;
    let mut names: Vec<String> = Vec::new();
    for (i, inst) in scene.instances.iter().enumerate() {
        let Some(model) = scene.models.get(inst.model as usize) else {
            continue;
        };
        let Some(bounds) = model.bounds() else {
            continue;
        };
        let world = bounds.transformed(inst.transform.matrix());
        let (lo, hi) = (world.min - Vec3::splat(0.1), world.max + Vec3::splat(0.1));
        if p.cmpge(lo).all() && p.cmple(hi).all() {
            // The model's levels of detail: the switch distances, and for each level its triangles and its materials, so
            // that a pop that is a level swap can be told from one that is not.
            let level = |parts: &[ss2_world::scene::ModelPart]| {
                let mut ids: Vec<u32> = parts.iter().map(|p| p.material).collect();
                ids.sort_unstable();
                ids.dedup();
                let looks: Vec<String> = ids
                    .iter()
                    .filter_map(|&m| scene.materials.get(m as usize))
                    .map(|m| match &m.shade {
                        Some(sh) => format!(
                            "shade{:?}{}{:?}",
                            sh.colour.map(|c| (c * 100.0).round() / 100.0),
                            if sh.full_bright { "!" } else { "" },
                            m.base_texture
                        ),
                        None => format!("plain{:?}{:?}", m.base_color, m.base_texture),
                    })
                    .collect();
                format!(
                    "{}t{}/m{:?}={}",
                    parts
                        .iter()
                        .map(|p| p.mesh.indices.len() / 3)
                        .sum::<usize>(),
                    if parts.iter().all(|p| p.mesh.lightmap_uvs.is_some()) {
                        "+lm"
                    } else if parts.iter().any(|p| p.mesh.lightmap_uvs.is_some()) {
                        "+some-lm"
                    } else {
                        "-lm"
                    },
                    ids,
                    looks.join(",")
                )
            };
            let mut levels = vec![level(&model.parts)];
            levels.extend(model.lods.coarser.iter().map(|l| level(l)));
            if std::env::var_os("SS2_FLICKER_MATERIALS").is_some() {
                for l in std::iter::once(&model.parts).chain(model.lods.coarser.iter()) {
                    for part in l {
                        let v = &part.mesh.vertices;
                        let n = v.len().max(1) as f32;
                        let len = |x: &ss2_render_api::scene_data::MeshVertex| {
                            Vec3::from(x.normal).length()
                        };
                        let mean = v.iter().fold(Vec3::ZERO, |a, x| a + Vec3::from(x.normal)) / n;
                        let (lo, hi) = v.iter().fold(
                            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
                            |(l, h), x| {
                                (l.min(Vec3::from(x.position)), h.max(Vec3::from(x.position)))
                            },
                        );
                        let uv = v
                            .iter()
                            .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, x| {
                                [
                                    a[0].min(x.uv[0]),
                                    a[1].min(x.uv[1]),
                                    a[2].max(x.uv[0]),
                                    a[3].max(x.uv[1]),
                                ]
                            });
                        eprintln!(
                            "FLICK mesh #{i} {} material {} verts {} normal len {:.2}..{:.2} mean {:.2?} box {:.2?}..{:.2?} uv {:.2?}",
                            model.name,
                            part.material,
                            v.len(),
                            v.iter().map(len).fold(f32::MAX, f32::min),
                            v.iter().map(len).fold(0.0, f32::max),
                            mean,
                            lo,
                            hi,
                            uv
                        );
                    }
                }
            }
            names.push(format!(
                "#{i} {} (switch {:?} levels {})",
                model.name,
                model.lods.limits,
                levels.join(" | ")
            ));
        }
    }
    names.truncate(4);
    // The placements whose boxes the ray crosses before it reaches the solid: what stands in front of it.
    let mut before: Vec<(f32, String)> = Vec::new();
    for (i, inst) in scene.instances.iter().enumerate() {
        let Some(model) = scene.models.get(inst.model as usize) else {
            continue;
        };
        let Some(bounds) = model.bounds() else {
            continue;
        };
        let world = bounds.transformed(inst.transform.matrix());
        let (lo, hi) = (world.min - Vec3::splat(0.1), world.max + Vec3::splat(0.1));
        let (mut t0, mut t1) = (0.0_f32, hit.distance);
        for axis in 0..3 {
            let (o, d) = (ray.origin[axis], ray.dir[axis]);
            if d.abs() < 1e-9 {
                if o < lo[axis] || o > hi[axis] {
                    t1 = -1.0;
                }
            } else {
                let (a, b) = ((lo[axis] - o) / d, (hi[axis] - o) / d);
                t0 = t0.max(a.min(b));
                t1 = t1.min(a.max(b));
            }
        }
        if t0 <= t1 {
            let switch = model
                .lods
                .limits
                .iter()
                .map(|l| format!("{l}"))
                .collect::<Vec<_>>()
                .join("/");
            before.push((
                t0,
                format!(
                    "{:.1}m #{i} {} (switch {switch})",
                    t0,
                    model.name.rsplit('/').next().unwrap_or(&model.name)
                ),
            ));
        }
    }
    before.sort_by(|a, b| a.0.total_cmp(&b.0));
    let before: Vec<String> = before.into_iter().take(5).map(|b| b.1).collect();
    format!(
        "{:.1} m at ({:.1},{:.1},{:.1}) in [{}] after [{}]",
        hit.distance,
        p.x,
        p.y,
        p.z,
        names.join("; "),
        before.join("; ")
    )
}

/// Write a strip of three frames of `spot` (the one before the worst, the worst, the one after; for stills, the darkest
/// and the brightest of the block) and their difference, enlarged, to `file`.
fn write_strip(run: &Run, size: (u32, u32), spot: &Spot, kind: Kind, file: &Path) {
    let (w, h) = (size.0 as usize, size.1 as usize);
    let (x0, y0, x1, y1) = spot.rect;
    let pad = 32;
    let (cx0, cy0) = (x0.saturating_sub(pad), y0.saturating_sub(pad));
    let (cx1, cy1) = ((x1 + pad).min(w), (y1 + pad).min(h));
    let scale = (400 / (cx1 - cx0).max(cy1 - cy0).max(1)).clamp(3, 8);
    let n = run.pictures.len();
    let w_at = spot.worst_frame.min(n - 1);
    let picks: [usize; 3] = match kind {
        Kind::Unstable => {
            let mean_at = |i: usize| -> f32 {
                let mut sum = 0.0;
                for y in y0..y1.min(h) {
                    for x in x0..x1.min(w) {
                        let p = &run.pictures[i][(y * w + x) * 4..][..3];
                        sum += f32::from(p[0]) + f32::from(p[1]) + f32::from(p[2]);
                    }
                }
                sum
            };
            let by_mean = |a: &usize, b: &usize| mean_at(*a).total_cmp(&mean_at(*b));
            let lo = (0..n).min_by(by_mean).unwrap_or(0);
            let hi = (0..n).max_by(by_mean).unwrap_or(0);
            [lo, hi, hi]
        }
        _ => [w_at.saturating_sub(1), w_at, (w_at + 1).min(n - 1)],
    };
    let panel_w = (cx1 - cx0) * scale;
    let panel_h = (cy1 - cy0) * scale;
    let (sw, sh) = (panel_w * 4 + 3 * 4, panel_h);
    let mut out = vec![40u8; sw * sh * 4];
    for (panel, frame) in [picks[0], picks[1], picks[2]].into_iter().enumerate() {
        blit(
            (&mut out, sw),
            panel * (panel_w + 4),
            (&run.pictures[frame], w),
            (cx0, cy0, cx1, cy1),
            scale,
            None,
        );
    }
    let (a, b) = (picks[0], picks[1]);
    blit(
        (&mut out, sw),
        3 * (panel_w + 4),
        (&run.pictures[b], w),
        (cx0, cy0, cx1, cy1),
        scale,
        Some(&run.pictures[a]),
    );
    let image = ss2_render::ImageRgba8 {
        width: sw as u32,
        height: sh as u32,
        pixels: out,
    };
    let _ = crate::screenshot::save_png(file, &image);
}

/// Copy the `rect` of `src` (a picture `w` wide) enlarged by `scale` to `out` (`sw` wide) at column `left`; with `against`, the
/// picture's absolute difference to that one times four.
fn blit(
    (out, sw): (&mut [u8], usize),
    left: usize,
    (src, w): (&[u8], usize),
    rect: (usize, usize, usize, usize),
    scale: usize,
    against: Option<&Vec<u8>>,
) {
    let (x0, y0, x1, y1) = rect;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) * 4;
            let mut px = [src[i], src[i + 1], src[i + 2]];
            if let Some(other) = against {
                for (c, v) in px.iter_mut().enumerate() {
                    *v = v.abs_diff(other[i + c]).saturating_mul(4);
                }
            }
            for dy in 0..scale {
                for dx in 0..scale {
                    let o = (((y - y0) * scale + dy) * sw + left + (x - x0) * scale + dx) * 4;
                    out[o..o + 3].copy_from_slice(&px);
                    out[o + 3] = 255;
                }
            }
        }
    }
}

/// Judge one run, print its spots and write the worst few pictures.
fn judge(
    stage: &mut Stage,
    rig: &mut Rig<'_>,
    run: &Run,
    (view, what, kind): (&View, &str, Kind),
    (folder, keep, time): (&Path, usize, f64),
) -> Result<usize, String> {
    let size = rig.size;
    let side = if kind == Kind::Unstable {
        STILL_BLOCK
    } else {
        MOVING_BLOCK
    };
    let blocks: Vec<Blocks> = grey_of(run, size).iter().map(|g| g.means(side)).collect();
    let cells: Vec<Cell> = match kind {
        Kind::Unstable => crate::flicker_scan::unstable(&blocks),
        Kind::Pop => crate::flicker_scan::pops(&blocks),
        Kind::Blink => crate::flicker_scan::blinks(&blocks),
    };
    let spots = crate::flicker_scan::group(kind, &cells, side);
    let greys = grey_of(run, size);
    for (k, spot) in spots.iter().enumerate() {
        let camera = &run.cameras[spot.worst_frame.min(run.cameras.len() - 1)];
        let there = what_is_there(stage, rig.scene, camera, size, spot);
        // A pop is a step that falls in one half of the frame's move; a thing that moves across the picture falls in both.
        let split = if kind == Kind::Pop && k < 10 && spot.worst_frame >= 1 {
            let n = spot.worst_frame;
            let (a, b) = (&run.cameras[n - 1], &run.cameras[n]);
            let mid = Camera {
                position: a.position.lerp(b.position, 0.5),
                rotation: a.rotation.slerp(b.rotation, 0.5),
                ..*a
            };
            let picture = stage.frame(rig, &mid, time, 0.0)?;
            let m = Grey::of_rgba(size.0 as usize, size.1 as usize, &picture);
            let (ga, gb) = (&greys[n - 1], &greys[n]);
            let (ma, mb, mm) = (
                rect_mean(ga, spot),
                rect_mean(gb, spot),
                rect_mean(&m, spot),
            );
            format!(" split {:.2}", (mm - ma).abs() / (mb - ma).abs().max(0.01))
        } else {
            String::new()
        };
        let file = format!("{}_{}_{}_{k}.png", view.name, what, kind.name());
        if k < keep {
            write_strip(run, size, spot, kind, &folder.join(&file));
        }
        if k < 12 {
            // The grey mean of the spot's rectangle in the frames round the worst: what the eye sees go up and down.
            let grey = grey_of_cached(&greys, spot);
            eprintln!(
                "FLICK spot {} {what} {} frames {}..{} rect {},{}..{},{} cells {} peak {:.0} total {:.0} means {} eye ({:.1},{:.1},{:.1}) looks at {}{}{}",
                view.name,
                kind.name(),
                spot.frames.0,
                spot.frames.1,
                spot.rect.0,
                spot.rect.1,
                spot.rect.2,
                spot.rect.3,
                spot.cells,
                spot.peak,
                spot.total,
                grey,
                camera.position.x,
                camera.position.y,
                camera.position.z,
                there,
                split,
                if k < keep {
                    format!(" picture {file}")
                } else {
                    String::new()
                },
            );
        }
    }
    Ok(spots.len())
}

/// The mean grey of `spot`'s rectangle in one picture.
fn rect_mean(g: &Grey, spot: &Spot) -> f32 {
    let (x0, y0, x1, y1) = spot.rect;
    let (mut sum, mut n) = (0u64, 0u64);
    for y in y0..y1.min(g.height) {
        for x in x0..x1.min(g.width) {
            sum += u64::from(g.pixels[y * g.width + x]);
            n += 1;
        }
    }
    sum as f32 / n.max(1) as f32
}

/// The mean grey of `spot`'s rectangle in the frames round its worst one (all of them for a run of six).
fn grey_of_cached(greys: &[Grey], spot: &Spot) -> String {
    let (from, to) = if greys.len() <= STILL_FRAMES {
        (0, greys.len())
    } else {
        (
            spot.worst_frame.saturating_sub(3),
            (spot.worst_frame + 4).min(greys.len()),
        )
    };
    let (x0, y0, x1, y1) = spot.rect;
    let means: Vec<String> = greys[from..to]
        .iter()
        .map(|g| {
            let (mut sum, mut n) = (0u32, 0u32);
            for y in y0..y1.min(g.height) {
                for x in x0..x1.min(g.width) {
                    sum += u32::from(g.pixels[y * g.width + x]);
                    n += 1;
                }
            }
            format!("{:.0}", sum as f32 / n.max(1) as f32)
        })
        .collect();
    format!("[{}]@{from}", means.join(" "))
}

fn number(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

/// Draw the level's views and judge them (module docs).
///
/// # Errors
/// When a frame cannot be drawn or the folder cannot be made.
pub(crate) fn run(
    rig: &mut Rig<'_>,
    base: &Camera,
    folder: &Path,
    level: &str,
) -> Result<(), String> {
    let folder = folder.join(level);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let size = rig.size;
    // A diagnosis aid: draw every model at the levels of detail of a distance 2^bias times as far.
    if let Some(bias) = std::env::var("SS2_FLICKER_LODBIAS")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        rig.renderer.set_lod_bias(bias);
    }
    let physics = ss2_world::collision::build_static(rig.scene).map_err(|e| e.to_string())?;
    let mut stage = Stage {
        physics,
        shadows: BlobShadows::default(),
        aspect: size.0 as f32 / size.1 as f32,
    };
    let eye_height = ss2_physics::controller::WalkConfig::PROVISIONAL.eye_height;
    let most_views = number("SS2_FLICKER_VIEWS", 12);
    let keep = number("SS2_FLICKER_KEEP", 3);
    let only = std::env::var("SS2_FLICKER_ONLY").unwrap_or_else(|_| "still,walk,turn,time".into());
    let wants = |what: &str| only.split(',').any(|w| w.trim() == what);
    let mut views = Vec::new();
    for (name, feet, yaw) in places(rig, number("SS2_FLICKER_PLACES", 4)) {
        let name = name.replace(['/', '\\', ' ', ':'], "_");
        for (k, turned) in [0.0f32, 120.0, 240.0].into_iter().enumerate() {
            views.push(View {
                name: format!("{name}-{k}"),
                eye: feet + Vec3::Y * eye_height,
                yaw: yaw + turned.to_radians(),
            });
        }
    }
    views.truncate(most_views);
    // `SS2_FLICKER_VIEW=text` keeps the views whose name has that text (to look at one find again).
    if let Ok(text) = std::env::var("SS2_FLICKER_VIEW") {
        views.retain(|v| v.name.contains(&text));
    }
    let mut totals: BTreeMap<&'static str, usize> = BTreeMap::new();
    for view in &views {
        eprintln!(
            "FLICK view {} at ({:.1},{:.1},{:.1}) yaw {:.0}",
            view.name,
            view.eye.x,
            view.eye.y,
            view.eye.z,
            view.yaw.to_degrees()
        );
        let mut time = 0.0f64;
        // Two frames that are not judged: what the last draw left (the particles' batches) is not what a frame of play has.
        for _ in 0..2 {
            stage.frame(rig, &camera_at(base, view.eye, view.yaw), time, 0.0)?;
        }
        // Time running first would change the particles for the runs after it, so it goes last.
        if wants("still") {
            let mut run = Run {
                pictures: Vec::new(),
                cameras: Vec::new(),
            };
            for (dx, dy, dz, dyaw) in HAIR {
                let camera = camera_at(
                    base,
                    view.eye + Vec3::new(dx, dy, dz),
                    view.yaw + dyaw.to_radians(),
                );
                run.pictures.push(stage.frame(rig, &camera, time, 0.0)?);
                run.cameras.push(camera);
            }
            *totals.entry("still").or_default() += judge(
                &mut stage,
                rig,
                &run,
                (view, "still", Kind::Unstable),
                (&folder, keep, time),
            )?;
        }
        if wants("walk") {
            // As far as the heading is free: a ray at the eye and one at the knees.
            let forward = Quat::from_rotation_y(view.yaw) * Vec3::NEG_Z;
            let free = [0.0, -1.2]
                .into_iter()
                .filter_map(|down| {
                    let from = view.eye + Vec3::Y * down;
                    stage
                        .physics
                        .raycast(
                            &Ray::new(from, forward)?,
                            WALK_LENGTH + 1.0,
                            &QueryFilter::default(),
                        )
                        .map(|h| h.distance)
                })
                .fold(WALK_LENGTH + 1.0, f32::min);
            let length = (free - 0.6).min(WALK_LENGTH);
            let frames = ((length / WALK_STEP) as usize).min(WALK_MAX_FRAMES);
            if frames < 24 {
                eprintln!("FLICK walk {} blocked after {:.1} m", view.name, free);
            } else {
                let mut run = Run {
                    pictures: Vec::new(),
                    cameras: Vec::new(),
                };
                for i in 0..frames {
                    let camera =
                        camera_at(base, view.eye + forward * (WALK_STEP * i as f32), view.yaw);
                    run.pictures.push(stage.frame(rig, &camera, time, 0.0)?);
                    run.cameras.push(camera);
                }
                *totals.entry("walk").or_default() += judge(
                    &mut stage,
                    rig,
                    &run,
                    (view, "walk", Kind::Pop),
                    (&folder, keep, time),
                )?;
            }
        }
        if wants("turn") {
            let mut run = Run {
                pictures: Vec::new(),
                cameras: Vec::new(),
            };
            for i in 0..TURN_FRAMES {
                let yaw = view.yaw + (TURN_DEGREES * i as f32 / TURN_FRAMES as f32).to_radians();
                let camera = camera_at(base, view.eye, yaw);
                run.pictures.push(stage.frame(rig, &camera, time, 0.0)?);
                run.cameras.push(camera);
            }
            *totals.entry("turn").or_default() += judge(
                &mut stage,
                rig,
                &run,
                (view, "turn", Kind::Pop),
                (&folder, keep, time),
            )?;
        }
        if wants("time") {
            let mut run = Run {
                pictures: Vec::new(),
                cameras: Vec::new(),
            };
            let camera = camera_at(base, view.eye, view.yaw);
            for _ in 0..TIME_FRAMES {
                time += 1.0 / 60.0;
                run.pictures
                    .push(stage.frame(rig, &camera, time, 1.0 / 60.0)?);
                run.cameras.push(camera);
            }
            *totals.entry("time").or_default() += judge(
                &mut stage,
                rig,
                &run,
                (view, "time", Kind::Blink),
                (&folder, keep, time),
            )?;
        }
    }
    eprintln!("FLICK level {level} views {} spots {totals:?}", views.len());
    Ok(())
}
