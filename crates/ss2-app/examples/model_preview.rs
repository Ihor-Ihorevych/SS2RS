//! Render every distinct puppet model of some levels alone, offscreen, for eyeballing skinning problems.
//!
//! ```text
//! SS2_DATA_DIR=... cargo run -p ss2-app --example model_preview -- <out-dir> <level-id>...
//! ```
//!
//! For every model: three poses (`bind`: each bone at the inverse of its inverse bind, so the mesh is drawn exactly
//! as authored; `rest`: the skeleton's own rest pose; `idle`: the idle clip at 0.25 s) from three angles
//! (`front`, `side`, `three-quarter`), plus the skeleton as debug lines. Writes `<out>/<level>/<model>_<pose>_<angle>.png`
//! and `<out>/<level>/index.md`. Nothing here is committed output: images stay local.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_game::weapon_data::nth_member;
use ss2_render::{Renderer, SkinnedDraw};
use ss2_render_api::scene_data::{AlphaMode, TextureData};
use ss2_render_api::{Camera, DebugColor, DebugLine, Projection};
use ss2_ui::Color;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, load_standalone_model};

const SIZE: u32 = 512;

fn resolve_model_path(vfs: &dyn Vfs, path: &VfsPath) -> Option<String> {
    let bytes = vfs.read(path).ok()?;
    let params = EntityParams::from_bytes(&bytes).ok()?;
    let body = nth_member(&params.root, "SPuppetParams", 1)?.as_object()?;
    nth_member(body, "SPuppetBodyParams", 1)
        .and_then(ParamValue::as_file)
        .map(str::to_string)
}

fn file_stem(p: &str) -> String {
    let name = p.rsplit(['/', '\\']).next().unwrap_or(p);
    name.trim_end_matches(".mdl").to_string()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(
        args.first()
            .expect("usage: model_preview <out-dir> <level>..."),
    );
    let data = std::env::var("SS2_DATA_DIR").expect("SS2_DATA_DIR");
    let vfs = ss2_vfs::mount_install(Path::new(&data)).expect("mount");
    let levels = ss2_vfs::levels::discover_levels(&vfs).expect("levels");
    let mut renderer = Renderer::new_offscreen((SIZE, SIZE)).expect("offscreen renderer");
    for id in &args[1..] {
        let level = levels.iter().find(|l| &l.id == id).expect("level id");
        let wld = vfs.read(&level.wld).expect("wld");
        let mut world = ss2_game::entities::GameplayWorld::new();
        world.spawn_level(&wld).expect("spawn");
        let spawners: Vec<_> = world.spawner_ids().collect();
        for s in spawners {
            let _ = world.trigger_spawner_spawn_one(s);
        }
        // model path -> (ep paths, puppet count)
        let mut models: BTreeMap<String, (Vec<String>, usize)> = BTreeMap::new();
        let mut unresolved: BTreeMap<String, usize> = BTreeMap::new();
        for p in world.alive_puppets() {
            let Some(ep) = p.params_path.clone() else {
                continue;
            };
            match VfsPath::new(&ep)
                .ok()
                .and_then(|path| resolve_model_path(&vfs, &path))
            {
                Some(m) => {
                    let e = models.entry(m).or_default();
                    if !e.0.contains(&ep) {
                        e.0.push(ep);
                    }
                    e.1 += 1;
                }
                None => *unresolved.entry(ep).or_default() += 1,
            }
        }
        let dir = out.join(id);
        std::fs::create_dir_all(&dir).expect("out dir");
        let mut index = format!("# {id}: puppet models\n\n");
        for (model_path, (eps, count)) in &models {
            let name = file_stem(model_path);
            eprintln!("{id}: {model_path}");
            let _ = writeln!(
                index,
                "## {name}\n\n- model: `{model_path}`\n- `.ep`: {}\n- puppets: {count}",
                eps.iter()
                    .map(|e| format!("`{e}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let note = render_model(&mut renderer, &vfs, model_path, &name, &dir);
            index.push_str(&note);
            index.push('\n');
        }
        if !unresolved.is_empty() {
            index.push_str("## Unresolved `.ep` files\n\n");
            for (ep, n) in &unresolved {
                let _ = writeln!(index, "- `{ep}` ({n} puppets)");
            }
        }
        std::fs::write(dir.join("index.md"), index).expect("index");
    }
}

fn render_model(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    model_path: &str,
    name: &str,
    dir: &Path,
) -> String {
    let mut note = String::new();
    let path = match VfsPath::new(model_path) {
        Ok(p) => p,
        Err(e) => return format!("- **bad path**: {e}\n"),
    };
    let built = match load_standalone_model(vfs, &path, &LoadOptions::default()) {
        Ok(b) => b,
        Err(e) => return format!("- **not loaded**: {e}\n"),
    };
    // Mesh facts straight from the file.
    if let Ok(bytes) = vfs.read(&path)
        && let Ok(model) = ss2_format_mdl::Model::from_bytes(&bytes)
    {
        let _ = writeln!(
            note,
            "- mesh source: {:?}",
            match model.mesh() {
                ss2_format_mdl::MeshSource::Embedded(m) => format!(
                    "embedded, {} LODs: {}",
                    m.lods.len(),
                    m.lods
                        .iter()
                        .map(|l| format!(
                            "[pc={} surfaces={} verts={}]",
                            l.is_for_pc(),
                            l.surfaces.len(),
                            l.surfaces.iter().map(|s| s.positions.len()).sum::<usize>()
                        ))
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
                ss2_format_mdl::MeshSource::External(p) => format!("external `{p}`"),
                ss2_format_mdl::MeshSource::None => "none".to_string(),
            }
        );
        let _ = writeln!(
            note,
            "- children (attachment slots): {}",
            model.children.len()
        );
    }
    for s in &built.skipped {
        let _ = writeln!(note, "- warning: {s}");
    }
    let Some(skinned) = &built.skinned else {
        let _ = writeln!(
            note,
            "- **no animated build** (drawn static in the game? puppet_render skips it)"
        );
        return note;
    };
    let bones = skinned.skeleton.bones().len();
    let verts: usize = skinned.parts.iter().map(|p| p.mesh.vertices.len()).sum();
    let tris: usize = skinned.parts.iter().map(|p| p.mesh.indices.len() / 3).sum();
    let unweighted: usize = skinned
        .parts
        .iter()
        .flat_map(|p| &p.mesh.vertices)
        .filter(|v| v.weights.iter().sum::<f32>() <= 0.0)
        .count();
    // The clip a living puppet idles with in the game (`puppet_render::resolve_clip`): an exact "idle" first, then
    // the loader's own default.
    let idle_index = skinned
        .animations
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case("idle"))
        .unwrap_or(skinned.default_animation as usize);
    let idle = &skinned.animations[idle_index];
    let _ = writeln!(
        note,
        "- skinned: {} parts, {verts} vertices ({unweighted} unweighted), {tris} triangles, {bones} bones, {} animations; idle = `{}` ({:.2} s)",
        skinned.parts.len(),
        skinned.animations.len(),
        idle.name,
        idle.duration
    );
    let _ = writeln!(
        note,
        "- animations: {}",
        skinned
            .animations
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        note,
        "- attachments: {} ({} filled, {} filled+shown)",
        skinned.attachments.len(),
        skinned
            .attachments
            .iter()
            .filter(|a| a.model.is_some())
            .count(),
        skinned
            .attachments
            .iter()
            .filter(|a| a.model.is_some() && !a.hidden)
            .count()
    );
    // Textures/materials.
    let mut missing_tex = 0;
    let white = TextureData::solid([255; 4]);
    let mut textures = Vec::new();
    for t in &built.textures {
        let h = if renderer.supports(t.format) {
            renderer.create_texture(t).ok()
        } else {
            None
        };
        textures.push(h.unwrap_or_else(|| {
            missing_tex += 1;
            renderer.create_texture(&white).expect("white")
        }));
    }
    for (i, part) in skinned.parts.iter().enumerate() {
        let m = &built.materials[part.material as usize];
        let _ = writeln!(
            note,
            "- part {i}: material {} texture {:?} colour {:?} alpha {:?}, {} verts",
            part.material,
            m.base_texture,
            m.base_color,
            m.alpha,
            part.mesh.vertices.len()
        );
    }
    if missing_tex > 0 {
        let _ = writeln!(
            note,
            "- warning: {missing_tex} textures not uploadable (white)"
        );
    }
    let meshes: Vec<_> = skinned
        .parts
        .iter()
        .map(|p| renderer.create_skinned_mesh(&p.mesh).expect("mesh"))
        .collect();
    // Poses.
    let bind: Vec<Mat4> = skinned
        .skeleton
        .inverse_binds()
        .iter()
        .map(|m| m.inverse())
        .collect();
    let rest = skinned
        .skeleton
        .model_transforms(&skinned.skeleton.rest_pose())
        .unwrap();
    let idle_pal = skinned.palette(idle_index, 0.25);
    // Rest vs bind: how far apart.
    let max_dev = bind
        .iter()
        .zip(&rest)
        .map(|(a, b)| (a.w_axis.truncate() - b.w_axis.truncate()).length())
        .fold(0.0f32, f32::max);
    let _ = writeln!(
        note,
        "- max |rest - bind| bone origin distance: {max_dev:.3}"
    );
    let bounds = skinned.bounds().unwrap();
    let center = (bounds.min + bounds.max) * 0.5;
    let radius = (bounds.max - bounds.min).length() * 0.5;
    let _ = writeln!(note, "- bind bounds: {:?} .. {:?}", bounds.min, bounds.max);
    for (pose, palette) in [("bind", &bind), ("rest", &rest), ("idle", &idle_pal)] {
        let draws: Vec<SkinnedDraw> = skinned
            .parts
            .iter()
            .zip(&meshes)
            .map(|(part, mesh)| {
                let m = &built.materials[part.material as usize];
                SkinnedDraw {
                    mesh: *mesh,
                    texture: m.base_texture.map(|t| textures[t as usize]),
                    tint: m.base_color,
                    alpha_cutoff: match m.alpha {
                        AlphaMode::Opaque => None,
                        AlphaMode::Mask { cutoff } => Some(cutoff),
                        AlphaMode::Blend => Some(0.5),
                    },
                    transform: Mat4::IDENTITY,
                    palette: palette.as_slice().into(),
                    bounds: ss2_render_api::Aabb::new(Vec3::splat(-1e4), Vec3::splat(1e4)),
                    lightmap: None,
                    shade: None,
                    refraction: None,
                    passes: Vec::new(),
                }
            })
            .collect();
        renderer.set_skinned(draws).expect("set_skinned");
        // Skeleton lines (on top).
        let mut lines = Vec::new();
        for (i, b) in skinned.skeleton.bones().iter().enumerate() {
            let at = palette[i].w_axis.truncate();
            if let Some(p) = b.parent.and_then(|p| skinned.skeleton.index_of(p)) {
                lines.push(DebugLine {
                    from: palette[p].w_axis.truncate(),
                    to: at,
                    color: DebugColor::YELLOW,
                    depth_test: false,
                });
            }
            let axis = radius * 0.03;
            lines.push(DebugLine {
                from: at,
                to: at + palette[i].x_axis.truncate().normalize_or_zero() * axis,
                color: DebugColor::RED,
                depth_test: false,
            });
        }
        renderer.set_debug_lines(&lines);
        for (angle, yaw) in [
            ("front", std::f32::consts::PI),
            ("side", std::f32::consts::FRAC_PI_2),
            ("threequarter", 0.75 * std::f32::consts::PI),
        ] {
            let rotation = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-0.15);
            let forward = rotation * Vec3::NEG_Z;
            let fov = 40f32.to_radians();
            let dist = radius / (fov * 0.5).sin() * 1.05;
            let camera = Camera {
                position: center - forward * dist,
                rotation,
                projection: Projection::Perspective {
                    fov_y: fov,
                    near: 0.05,
                },
            };
            let img = renderer
                .render_world_to_image(&camera, None, Color([0.25, 0.3, 0.35, 1.0]))
                .expect("render");
            let png = ss2_render::golden::encode_png(&img).expect("png");
            std::fs::write(dir.join(format!("{name}_{pose}_{angle}.png")), png).expect("write");
        }
    }
    renderer.set_debug_lines(&[]);
    note
}
