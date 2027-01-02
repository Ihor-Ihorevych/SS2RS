//! The bodies of the projectiles in flight (roadmap T04-056): rockets, grenades, cannon balls and enemy shots, each
//! its parameter file's model at the place the game has it. **Presentation only**: it reads
//! `ProjectileWorld::views` and nothing reaches back.
//!
//! **The original's rules** (`docs/re/projectile-classes.md` section 5.1, and read in the decompiled game module):
//!
//! * The model is stretched by `bp_fStretch` to `bp_fStretchMax` with the fire power.
//! * It looks **along the direction it was launched in** (level for `bp_bHorizontalProjectile`), not along its
//!   velocity: a falling grenade does not nose over. It is given a spin at creation, each of heading, pitch and bank
//!   a random rate between `bp_vMinRandomRotation` and `bp_vMaxRandomRotation`.
//! * Only a **homing** projectile is turned as it steers. With `bp_bUpwardProjectile` unset it keeps its own up
//!   (turned the shortest way); set, it looks along its velocity with the world's up, but only when its launch
//!   attitude was not upright (the up axis' height at most 0.99: a level launch keeps its first look).
//! * The model's `Alive` animation (through its animation scheme) loops from the launch.
//!
//! **Drawn** as plain world batches; surfaces whose material blends (laser bolts, plasma and fire balls) go to the
//! particle layer with their own blend mode, and glass ones (Prince Chan's breath) to the refraction pass. An animated model is baked into a few poses of its `Alive` loop, up to
//! [`POSES_PER_SECOND`] a second, rather than skinned on the GPU. Two models have no mesh for the PC (the flames):
//! their projectiles are their particle trails alone.
//!
//! **Chosen here** (not the original's): the random numbers of the spin (a function of the projectile's number, so
//! nothing in the game is drawn from); the spin a bouncing grenade or cannon ball takes from its touches is the game's `ProjectileView::turned` (a solid ball of a provisional radius).
//!
//! Every file's model is read and uploaded with the level (T09-282): reading one in the frame its first
//! projectile appears held that frame up by about 10 ms.

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_bmf::MaterialRef;
use ss2_format_mdl::{MeshSource, Model, SurfaceMaterial};
use ss2_format_mtr::{Material, MaterialFile, Param};
use ss2_game::combat_fx::{ProjectileSource, ProjectileView};
use ss2_game::combat_fx_data::{self, ProjectileVisual};
use ss2_game::model_clips::ModelClips;
use ss2_render::{
    MeshHandle, PassLook, RefractionBatch, Renderer, ShadeLook, TextureHandle, WorldBatch,
};
use ss2_render_api::particles::{ParticleBlend, ParticleVertex};
use ss2_render_api::scene_data::{AlphaMode, MaterialData, MeshData, MeshVertex, TextureData};
use ss2_render_api::skinning::skin_matrices;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, StandaloneModel, load_standalone_model};
use ss2_world::scene::{AnimationPlayer, SkinnedModelData};

use crate::level_session::{GlassPart, alpha_cutoff, is_glass, pass_looks, shade_look};
use crate::particles_view::read_texture;

/// The poses baked per second of an animated model's loop.
const POSES_PER_SECOND: f32 = 30.0;
/// The most poses baked of one model.
const MAX_POSES: usize = 64;
/// The most bodies drawn at once.
const MAX_BODIES: usize = 512;
/// How upright (the height of its up axis) a launch must be for an `upward` homing projectile to keep its look.
const UPRIGHT: f32 = 0.99;
/// The animation term a projectile plays from its launch.
const ALIVE: &str = "Alive";

/// A rotation whose forward (-Z) is `forward`, turned by heading and pitch only (no bank).
fn looking_along(forward: Vec3) -> Quat {
    let forward = forward.try_normalize().unwrap_or(Vec3::NEG_Z);
    let heading = (-forward.x).atan2(-forward.z);
    let pitch = forward.y.clamp(-1.0, 1.0).asin();
    Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch)
}

/// A number in 0..1 for `n` (SplitMix64's mixer).
fn unit(n: u64) -> f32 {
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 40) as f32 / (1u32 << 24) as f32
}

/// The spin of projectile number `id`: heading, pitch and bank in degrees per second, each between `bounds`.
pub(crate) fn spin_of(bounds: (Vec3, Vec3), id: u64) -> Vec3 {
    let roll = |axis: u64| unit(id.wrapping_mul(3).wrapping_add(axis));
    bounds.0 + (bounds.1 - bounds.0) * Vec3::new(roll(0), roll(1), roll(2))
}

/// How the model of `view` is turned (module docs).
pub(crate) fn rotation_of(visual: &ProjectileVisual, view: &ProjectileView) -> Quat {
    let mut facing = view.facing;
    if visual.horizontal {
        facing.y = 0.0;
    }
    let facing = facing.try_normalize().unwrap_or(Vec3::NEG_Z);
    let launch = looking_along(facing);
    if view.homing
        && let Some(now) = view.velocity.try_normalize()
        && now.dot(facing) < 1.0 - 1e-6
    {
        if !visual.upward {
            return Quat::from_rotation_arc(facing, now) * launch;
        }
        return if (launch * Vec3::Y).y.abs() <= UPRIGHT {
            looking_along(now)
        } else {
            launch
        };
    }
    let spin = spin_of(visual.spin, view.id.0);
    // Heading turns about the model's up, pitch about its right, bank about its length.
    let rate = Vec3::new(spin.y, spin.x, spin.z) * (std::f32::consts::PI / 180.0);
    // Its own spin in the air stops at its first touch: from then on the touches turn it.
    let flown = view.touched_at.map_or(view.age, |at| at.min(view.age));
    view.turned * launch * Quat::from_scaled_axis(rate * flown)
}

/// A solid part of a pose.
pub(crate) struct Solid {
    pub(crate) mesh: MeshData,
    /// An index into [`Look::textures`].
    pub(crate) texture: Option<usize>,
    pub(crate) tint: [f32; 4],
    pub(crate) cutoff: Option<f32>,
    /// The material, whose shade textures and later configs are drawn as a level's are (T04-062: a cannon ball has no
    /// base texture, its look is in its other layers).
    pub(crate) material: MaterialData,
}

/// A blended surface of a pose: triangles, three corners each.
pub(crate) struct Glow {
    pub(crate) blend: ParticleBlend,
    pub(crate) color: [u8; 4],
    /// An index into [`Look::textures`].
    pub(crate) texture: Option<usize>,
    pub(crate) corners: Vec<(Vec3, [f32; 2])>,
}

/// A glass part of a pose (T04-087).
pub(crate) struct Glass {
    pub(crate) mesh: MeshData,
    /// The coordinates of its shade mask.
    pub(crate) mask_uvs: Option<Vec<[f32; 2]>>,
    pub(crate) material: MaterialData,
}

/// One pose of a model.
#[derive(Default)]
pub(crate) struct Pose {
    pub(crate) solid: Vec<Solid>,
    pub(crate) glow: Vec<Glow>,
    pub(crate) glass: Vec<Glass>,
}

/// What one projectile file's body is, read from the data.
pub(crate) struct Look {
    pub(crate) visual: ProjectileVisual,
    /// None for a model with nothing to draw; more than one for an animated model.
    pub(crate) poses: Vec<Pose>,
    /// Seconds each pose is shown.
    pub(crate) pose_seconds: f32,
    pub(crate) textures: Vec<TextureData>,
}

fn read(vfs: &dyn Vfs, path: &str) -> Result<Vec<u8>, String> {
    let vpath = VfsPath::new(path).map_err(|e| format!("{path}: {e}"))?;
    vfs.read(&vpath).map_err(|e| format!("{path}: {e}"))
}

/// A blended surface of a model's own mesh.
struct Blended {
    blend: ParticleBlend,
    color: [u8; 4],
    texture: Option<String>,
    corners: Vec<(Vec3, [f32; 2])>,
}

/// The surfaces of `model`'s own PC mesh whose material blends, in order.
fn blended_surfaces(vfs: &dyn Vfs, model: &Model) -> Vec<Blended> {
    let MeshSource::Embedded(mesh) = model.mesh() else {
        return Vec::new();
    };
    let Some(lod) = mesh.lods.iter().find(|l| l.is_for_pc()) else {
        return Vec::new();
    };
    let external = |path: &str| -> Option<Material> {
        let file = MaterialFile::from_bytes(&read(vfs, path).ok()?).ok()?;
        file.presets.into_iter().next()
    };
    let mut out = Vec::new();
    for (i, surface) in lod.surfaces.iter().enumerate() {
        let material = match model.surface_material(0, lod, i) {
            SurfaceMaterial::Mesh(MaterialRef::Embedded(id))
            | SurfaceMaterial::Model(MaterialRef::Embedded(id)) => model.material(*id).cloned(),
            SurfaceMaterial::Mesh(MaterialRef::External(path))
            | SurfaceMaterial::Model(MaterialRef::External(path)) => external(path),
            _ => None,
        };
        let Some(config) = material
            .as_ref()
            .and_then(|m| m.configs.iter().find(|c| c.platform_mask & 1 != 0))
        else {
            continue;
        };
        let blend = match config.common_param(1) {
            Some(Param::BlendType(code)) => ParticleBlend::from_gfu(*code),
            _ => ParticleBlend::Opaque,
        };
        if blend == ParticleBlend::Opaque {
            continue;
        }
        let color = match config.param(1) {
            Some(Param::Color(argb)) => {
                let [a, r, g, b] = argb.to_be_bytes();
                [r, g, b, a]
            }
            _ => [128, 128, 128, 255],
        };
        let uv = surface.uv_sets.first();
        let corners = surface
            .indices
            .iter()
            .filter_map(|&i| {
                let at = usize::from(i);
                let uv = uv
                    .and_then(|set| set.get(at))
                    .copied()
                    .unwrap_or([0.0, 0.0]);
                Some((Vec3::from(*surface.positions.get(at)?), uv))
            })
            .collect();
        out.push(Blended {
            blend,
            color,
            texture: config.base_color_texture().map(str::to_string),
            corners,
        });
    }
    out
}

/// The animation a projectile of the model at `path` plays from its launch.
fn alive_animation(vfs: &dyn Vfs, path: &str, skinned: &SkinnedModelData) -> u32 {
    let clip = ModelClips::load(vfs, path).ok().and_then(|c| {
        c.resolve(ALIVE)
            .alternatives
            .first()
            .map(|a| a.clip.clone())
    });
    clip.and_then(|clip| skinned.animations.iter().position(|a| a.name == clip))
        .map_or(skinned.default_animation, |i| i as u32)
}

/// Whether a part of `material` is drawn as blended triangles, and not as a solid one by its look and passes. A part laid
/// over another (T04-154) is nothing but passes, which blend by themselves.
fn glows(material: &MaterialData) -> bool {
    let laid_over =
        material.base_color[3] == 0.0 && material.passes.first().is_some_and(|p| p.replaces_base);
    material.alpha == AlphaMode::Blend && !laid_over
}

/// The poses of an animated model through one loop of `animation`: each part's vertices moved by its bones.
fn baked(
    built: &StandaloneModel,
    skinned: &SkinnedModelData,
    animation: u32,
    blends: &[Blended],
) -> (Vec<Pose>, f32) {
    let duration = skinned
        .animations
        .get(animation as usize)
        .map_or(0.0, |a| a.duration);
    let count = ((duration * POSES_PER_SECOND).ceil() as usize).clamp(1, MAX_POSES);
    let step = duration / count as f32;
    let player = AnimationPlayer::looping(animation, 0.0);
    let poses = (0..count)
        .map(|n| {
            let palette = skinned.palette_of(&player, n as f32 * step);
            let mut pose = Pose::default();
            let mut blend = blends.iter();
            for part in &skinned.parts {
                let Ok(bones) = skin_matrices(&palette, &part.mesh.inverse_bind) else {
                    continue;
                };
                let mut tangents = Vec::with_capacity(part.mesh.vertices.len());
                let vertices: Vec<MeshVertex> = part
                    .mesh
                    .vertices
                    .iter()
                    .map(|v| {
                        let total: f32 = v.weights.iter().sum();
                        let moved = |p: Vec3, w: f32| {
                            if total <= 0.0 {
                                return p;
                            }
                            v.joints
                                .iter()
                                .zip(v.weights)
                                .filter_map(|(&j, share)| {
                                    let m = bones.get(usize::from(j))?;
                                    Some((*m * p.extend(w)).truncate() * (share / total))
                                })
                                .sum()
                        };
                        let [x, y, z, side] = v.tangent;
                        tangents.push(
                            moved(Vec3::new(x, y, z), 0.0)
                                .try_normalize()
                                .map_or([0.0; 4], |t| t.extend(side).to_array()),
                        );
                        MeshVertex {
                            position: moved(Vec3::from(v.position), 1.0).to_array(),
                            normal: moved(Vec3::from(v.normal), 0.0)
                                .try_normalize()
                                .unwrap_or(Vec3::Y)
                                .to_array(),
                            uv: v.uv,
                        }
                    })
                    .collect();
                let Some(material) = built.materials.get(part.material as usize) else {
                    continue;
                };
                let texture = material.base_texture.map(|t| t as usize);
                if glows(material) {
                    // T04-062: by its own material when that says how it blends; the model's blended surfaces in
                    // order only for a material that does not (the cursor moves on for every blended part).
                    let by_order = blend
                        .next()
                        .map_or((ParticleBlend::Additive, [128, 128, 128, 255]), |b| {
                            (b.blend, b.color)
                        });
                    let (mode, color) = match &material.shade {
                        Some(s) if s.blend != ParticleBlend::Opaque => (
                            s.blend,
                            s.colour.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8),
                        ),
                        _ => by_order,
                    };
                    pose.glow.push(Glow {
                        blend: mode,
                        color,
                        texture,
                        corners: part
                            .mesh
                            .indices
                            .iter()
                            .filter_map(|&i| vertices.get(i as usize))
                            .map(|v| (Vec3::from(v.position), v.uv))
                            .collect(),
                    });
                } else {
                    pose.solid.push(Solid {
                        mesh: MeshData {
                            vertices,
                            indices: part.mesh.indices.clone(),
                            lightmap_uvs: None,
                            tangents: Some(tangents),
                        },
                        texture,
                        tint: material.base_color,
                        cutoff: alpha_cutoff(material),
                        material: material.clone(),
                    });
                }
            }
            pose
        })
        .collect();
    (poses, step)
}

/// The body of the projectile of the parameter file at `path`.
///
/// # Errors
/// The parameter file or its model cannot be read. A model that cannot be built (no mesh for the PC) is not an
/// error: it has no pose.
pub(crate) fn look_of(vfs: &dyn Vfs, path: &str) -> Result<Look, String> {
    let visual = combat_fx_data::projectile_visual(vfs, path)?;
    let mut look = Look {
        visual,
        poses: Vec::new(),
        pose_seconds: 0.0,
        textures: Vec::new(),
    };
    let model_path = look.visual.model.clone();
    let model =
        Model::from_bytes(&read(vfs, &model_path)?).map_err(|e| format!("{model_path}: {e}"))?;
    let vpath = VfsPath::new(&model_path).map_err(|e| format!("{model_path}: {e}"))?;
    let built = match load_standalone_model(vfs, &vpath, &LoadOptions::default()) {
        Ok(b) => b,
        Err(e) => {
            tracing::debug!(model = %model_path, error = %e, "projectile with nothing to draw");
            return Ok(look);
        }
    };
    let blends = blended_surfaces(vfs, &model);
    look.textures.clone_from(&built.textures);
    if let Some(skinned) = &built.skinned {
        let animation = alive_animation(vfs, &model_path, skinned);
        (look.poses, look.pose_seconds) = baked(&built, skinned, animation, &blends);
        return Ok(look);
    }
    let mut pose = Pose::default();
    for part in &built.model.parts {
        let Some(material) = built.materials.get(part.material as usize) else {
            continue;
        };
        if is_glass(material) {
            pose.glass.push(Glass {
                mesh: part.mesh.clone(),
                mask_uvs: part.mask_uvs.clone(),
                material: material.clone(),
            });
        } else if !glows(material) {
            pose.solid.push(Solid {
                mesh: part.mesh.clone(),
                texture: material.base_texture.map(|t| t as usize),
                tint: material.base_color,
                cutoff: alpha_cutoff(material),
                material: material.clone(),
            });
        }
    }
    for surface in blends {
        let texture = surface.texture.as_deref().and_then(|p| {
            let data = read_texture(vfs, p)
                .inspect_err(|e| tracing::debug!(texture = p, error = %e, "not read"))
                .ok()?;
            look.textures.push(data);
            Some(look.textures.len() - 1)
        });
        pose.glow.push(Glow {
            blend: surface.blend,
            color: surface.color,
            texture,
            corners: surface.corners,
        });
    }
    if !pose.solid.is_empty() || !pose.glow.is_empty() || !pose.glass.is_empty() {
        look.poses.push(pose);
    }
    Ok(look)
}

/// A solid part on the GPU.
struct GpuSolid {
    mesh: MeshHandle,
    texture: Option<TextureHandle>,
    tint: [f32; 4],
    cutoff: Option<f32>,
    shade: Option<ShadeLook>,
    passes: Vec<PassLook>,
}

/// A pose on the GPU: its meshes, and its blended triangles with their textures.
struct GpuPose {
    solid: Vec<GpuSolid>,
    glow: Vec<(Option<TextureHandle>, Glow)>,
    glass: Vec<GlassPart>,
}

struct Body {
    visual: ProjectileVisual,
    poses: Vec<GpuPose>,
    pose_seconds: f32,
}

/// Put `look` on the GPU.
fn upload(renderer: &mut Renderer, look: Look) -> Body {
    let white = TextureData::solid([255; 4]);
    // A glow is drawn as particles are, whose pictures the texture detail leaves whole (T04-193).
    let glows: std::collections::BTreeSet<usize> = look
        .poses
        .iter()
        .flat_map(|pose| pose.glow.iter().filter_map(|g| g.texture))
        .collect();
    let textures: Vec<Option<TextureHandle>> = look
        .textures
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let data = if renderer.supports(t.format) {
                t
            } else {
                &white
            };
            let uploaded = if glows.contains(&i) {
                renderer.create_texture_whole(data)
            } else {
                renderer.create_texture(data)
            };
            uploaded
                .inspect_err(|e| tracing::warn!(error = %e, "projectile texture not uploaded"))
                .ok()
        })
        .collect();
    // A glass look names its textures by index: it is drawn only when all of them were uploaded.
    let glass_textures: Option<Vec<TextureHandle>> = textures.iter().copied().collect();
    let texture = |i: Option<usize>| i.and_then(|i| textures.get(i).copied().flatten());
    let poses = look
        .poses
        .into_iter()
        .map(|pose| GpuPose {
            solid: pose
                .solid
                .into_iter()
                .filter_map(|s| {
                    let mesh = renderer
                        .create_mesh(&s.mesh)
                        .inspect_err(|e| tracing::warn!(error = %e, "projectile mesh not uploaded"))
                        .ok()?;
                    let layer = |t: u32| texture(Some(t as usize));
                    Some(GpuSolid {
                        mesh,
                        texture: texture(s.texture),
                        tint: s.tint,
                        cutoff: s.cutoff,
                        shade: shade_look(&s.material, false, layer),
                        passes: pass_looks(&s.material, false, layer),
                    })
                })
                .collect(),
            glow: pose
                .glow
                .into_iter()
                .map(|g| (texture(g.texture), g))
                .collect(),
            glass: pose
                .glass
                .iter()
                .filter_map(|g| {
                    GlassPart::upload(
                        renderer,
                        &g.mesh,
                        g.mask_uvs.as_deref(),
                        &g.material,
                        glass_textures.as_deref()?,
                    )
                    .inspect_err(|e| tracing::warn!(error = %e, "projectile glass not uploaded"))
                    .ok()
                    .flatten()
                })
                .collect(),
        })
        .collect();
    Body {
        visual: look.visual,
        poses,
        pose_seconds: look.pose_seconds,
    }
}

/// A run of blended triangles in world space.
pub(crate) struct GlowRun {
    /// The texture repeats outside 0 to 1.
    pub(crate) tiled: bool,
    pub(crate) texture: Option<TextureHandle>,
    pub(crate) blend: ParticleBlend,
    pub(crate) vertices: Vec<ParticleVertex>,
}

/// This frame's bodies.
#[derive(Default)]
pub(crate) struct Bodies {
    /// The solid parts, to send with the world.
    pub(crate) batches: Vec<WorldBatch>,
    /// The blended parts, to send with the particles.
    pub(crate) glow: Vec<GlowRun>,
    /// The glass parts, for the refraction pass (T04-087).
    pub(crate) glass: Vec<RefractionBatch>,
    /// How many projectiles have a body this frame.
    pub(crate) drawn: usize,
}

/// The projectile bodies of the level being played.
#[derive(Default)]
pub(crate) struct ProjectileModels {
    /// The parameter files by source, listed the first time one is needed.
    files: Option<BTreeMap<ProjectileSource, String>>,
    /// Each file's body (`None`: it could not be read).
    bodies: BTreeMap<ProjectileSource, Option<Body>>,
    /// The renderer's world the handles belong to.
    generation: Option<u64>,
}

impl ProjectileModels {
    /// Every projectile file there is, for [`Self::load`].
    pub(crate) fn sources(&mut self, renderer: &Renderer, vfs: &dyn Vfs) -> Vec<ProjectileSource> {
        self.keep_up(renderer);
        self.files(vfs).keys().copied().collect()
    }

    /// The parameter file of `source`, for reading ahead (T02-047).
    pub(crate) fn file_of(&mut self, vfs: &dyn Vfs, source: ProjectileSource) -> Option<String> {
        self.files(vfs).get(&source).cloned()
    }

    /// Read and upload the body of the file of `source` now. Returns its model, which may break as it bursts.
    pub(crate) fn load(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        source: ProjectileSource,
    ) -> Option<String> {
        self.keep_up(renderer);
        self.body(renderer, vfs, source)
            .map(|body| body.visual.model.clone())
    }

    /// Forget the uploads of a renderer world that is gone.
    fn keep_up(&mut self, renderer: &Renderer) {
        let generation = renderer.world_generation();
        if self.generation != Some(generation) {
            self.bodies.clear();
            self.generation = Some(generation);
        }
    }

    /// The parameter files by source, listed once.
    fn files(&mut self, vfs: &dyn Vfs) -> &BTreeMap<ProjectileSource, String> {
        self.files.get_or_insert_with(|| {
            combat_fx_data::projectile_files(vfs)
                .into_iter()
                .map(|p| (ProjectileSource::of(&p), p))
                .collect()
        })
    }

    /// The body of the file of `source`, read and uploaded if it is not yet.
    fn body(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        source: ProjectileSource,
    ) -> Option<&Body> {
        if !self.bodies.contains_key(&source) {
            let body = self.files(vfs).get(&source).and_then(|path| {
                crate::load_ahead::memo("look", &crate::load_ahead::key_of(path), || {
                    look_of(vfs, path)
                })
                .inspect_err(|e| tracing::warn!(error = %e, "projectile not drawn"))
                .ok()
                .map(|look| upload(renderer, look))
            });
            self.bodies.insert(source, body);
        }
        self.bodies.get(&source).and_then(Option::as_ref)
    }

    /// The bodies of the projectiles `views` names, as they are now.
    pub(crate) fn draw(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        views: impl IntoIterator<Item = ProjectileView>,
    ) -> Bodies {
        self.keep_up(renderer);
        // The places of each pose of each file.
        let mut places: BTreeMap<(ProjectileSource, usize), Vec<Mat4>> = BTreeMap::new();
        let mut out = Bodies::default();
        for view in views.into_iter().take(MAX_BODIES) {
            let Some(body) = self.body(renderer, vfs, view.source) else {
                continue;
            };
            if body.poses.is_empty() {
                continue;
            }
            let pose = if body.pose_seconds > 0.0 {
                (view.age.max(0.0) / body.pose_seconds) as usize % body.poses.len()
            } else {
                0
            };
            let place = Mat4::from_scale_rotation_translation(
                Vec3::splat(body.visual.stretch_at(view.fire_power)),
                rotation_of(&body.visual, &view),
                view.position,
            );
            if !place.is_finite() {
                continue;
            }
            places.entry((view.source, pose)).or_default().push(place);
            out.drawn += 1;
        }
        for ((source, pose), instances) in places {
            let Some(pose) = self
                .bodies
                .get(&source)
                .and_then(Option::as_ref)
                .and_then(|b| b.poses.get(pose))
            else {
                continue;
            };
            out.batches.extend(pose.solid.iter().map(|s| WorldBatch {
                mesh: s.mesh,
                texture: s.texture,
                tint: s.tint,
                alpha_cutoff: s.cutoff,
                instances: instances.clone(),
                lightmap: None,
                shade: s.shade.clone(),
                passes: s.passes.clone(),
            }));
            out.glass
                .extend(pose.glass.iter().map(|g| g.batch(instances.clone())));
            for (texture, glow) in &pose.glow {
                let vertices = instances
                    .iter()
                    .flat_map(|place| {
                        glow.corners.iter().map(|&(position, uv)| ParticleVertex {
                            position: place.transform_point3(position).to_array(),
                            uv,
                            color: glow.color,
                        })
                    })
                    .collect();
                out.glow.push(GlowRun {
                    tiled: false,
                    texture: *texture,
                    blend: glow.blend,
                    vertices,
                });
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "projectile_render_tests.rs"]
mod tests;
