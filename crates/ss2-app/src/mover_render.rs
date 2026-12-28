//! Drawing the placements a mover carries at their live placement (roadmap T07-059, next to
//! `crate::door_render`).
//!
//! The level loader bakes every placement into the scene once, so a lift's platform would stay where
//! the file puts it. `GameData::load` therefore takes the placements the data parents to a mover out of
//! the scene ([`ss2_world::scene::LevelScene::detach_entities`]; they are in neither the baked batches
//! nor the static collision any more) and [`build`] draws them here instead, as part of the one skinned
//! pool: [`pose`] moves each one to `GameplayWorld::mover_part_matrix` every frame with
//! `Renderer::set_skinned_transform`.
//!
//! **Static placements are drawn as one-bone skinned meshes.** The renderer can only replace the whole
//! static world at once (`Renderer::set_world` rebuilds a bind group per batch), which every frame a lift
//! moves would be thousands of buffers; a skinned draw's matrix is one 64-byte write. A static part's mesh
//! becomes a skinned mesh with every vertex on one bone whose palette is the identity ([`one_bone`]), so
//! it looks exactly as the static batch would. Animated placements are drawn as they are and keep posing
//! their own animation ([`pose`] re-poses them like `crate::level_session::pose_skinned` does the level's
//! own animated placements).
//!
//! The draws are appended to `WorldUpload::base_skinned` straight after the level's own animated
//! placements, so the puppets' and doors' draws that follow keep their own indices, and so does
//! `pose_skinned`'s `0..n` range.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::Mat4;
use ss2_game::entities::GameplayWorld;
use ss2_render::{
    LayeredBatch, MeshHandle, Renderer, SkinnedDraw, SkinnedMeshHandle, TextureHandle, WaterBatch,
};
use ss2_render_api::Aabb;
use ss2_render_api::scene_data::MeshData;
use ss2_render_api::skinning::{SkinnedMeshData, SkinnedVertex};
use ss2_world::scene::{AnimationPlayer, Instance, LevelScene, ModelPart};

use crate::level_session::{
    MeshUvs, alpha_cutoff, create_skinned_part_mesh, layered_batch, model_part_uvs, part_lightmap,
    pass_looks, refraction_look, shade_look, skinned_part_uvs, skinned_refraction, water_batch,
};
use crate::puppet_glide::Ahead;
use ss2_game::coop::TICK_HZ;

/// A static mesh as a skinned one with a single bone every vertex follows fully (module docs).
pub(crate) fn one_bone(mesh: &MeshData) -> SkinnedMeshData {
    SkinnedMeshData {
        vertices: mesh
            .vertices
            .iter()
            .enumerate()
            .map(|(i, v)| SkinnedVertex {
                position: v.position,
                normal: v.normal,
                uv: v.uv,
                joints: [0; 4],
                weights: [1.0, 0.0, 0.0, 0.0],
                tangent: mesh
                    .tangents
                    .as_ref()
                    .and_then(|t| t.get(i))
                    .copied()
                    .unwrap_or_default(),
            })
            .collect(),
        indices: mesh.indices.clone(),
        inverse_bind: vec![Mat4::IDENTITY],
        lightmap_uvs: mesh.lightmap_uvs.clone(),
        shapes: Vec::new(),
    }
}

/// Upload a static model part's mesh as a skinned one with a single bone ([`one_bone`]), with the further coordinates
/// `uvs` says its material reads.
pub(crate) fn create_one_bone_mesh(
    renderer: &mut Renderer,
    part: &ModelPart,
    uvs: MeshUvs,
) -> Result<SkinnedMeshHandle, ss2_render::RenderError> {
    let mesh = one_bone(&part.mesh);
    match (&part.mask_uvs, &part.third_uvs) {
        (Some(second), Some(third)) if uvs.second && uvs.third => {
            renderer.create_skinned_mesh_with_third_uvs(&mesh, second, third)
        }
        (Some(second), _) if uvs.second => {
            renderer.create_skinned_mesh_with_second_uvs(&mesh, second)
        }
        _ => renderer.create_skinned_mesh(&mesh),
    }
}

/// Which extra coordinates a carried static part's mesh is uploaded with (T04-084, T04-086): its model's own material
/// reads shade textures there. A placement's own material comes from the same preset, so it reads them on the same
/// UV maps.
fn second_uvs_of(scene: &LevelScene, part: &ModelPart) -> MeshUvs {
    scene
        .materials
        .get(part.material as usize)
        .map(|m| model_part_uvs(m, part))
        .unwrap_or_default()
}

/// Whether a carried static part's mesh is uploaded with its second coordinates because its refraction reads its
/// shade mask there (T04-080).
fn mask_uvs_of(scene: &LevelScene, part: &ModelPart) -> bool {
    part.mask_uvs.is_some()
        && scene
            .materials
            .get(part.material as usize)
            .and_then(|m| m.refraction.as_ref())
            .is_some_and(|r| r.mask.is_some())
}

/// One detached placement's draws.
#[derive(Clone, Debug)]
struct PartDraws {
    /// The renderer's skinned index of its first draw.
    first: usize,
    /// How many draws (one per part of its model).
    count: usize,
    /// For an animated placement: its model and own player, to re-pose it every frame.
    animated: Option<(usize, AnimationPlayer)>,
    /// The water batches (one instance each, [`CarriedWater`]) of its water parts, moved with it (T04-088).
    water: Vec<usize>,
    /// The same of its layered ground parts ([`CarriedLayered`], T04-154).
    layered: Vec<usize>,
}

/// What [`build`] drew: the detached placements' draws in the renderer's skinned pool, in the order
/// `GameplayWorld::register_mover_parts` numbers them (the scene's static ones, then its animated ones).
#[derive(Clone, Debug, Default)]
pub(crate) struct MoverDraws {
    parts: Vec<PartDraws>,
    /// The matrix each part was last given, so an unmoved part costs nothing.
    last: Vec<Mat4>,
    /// The pool was sent again since: the renderer has the baked matrices, whatever `last` says.
    resent: bool,
    /// A co-op host's tick and how far into the next one the frame is, seconds (T09-882): every part is drawn on from the
    /// tick as far as that. `None` in a game stepped with the frame.
    ahead: Option<(u32, f32)>,
    /// Each part's way over the last tick ([`Ahead`]).
    on: Vec<Ahead>,
}

impl MoverDraws {
    /// Say where the frame is in the host's ticks (`None` for a game that is stepped to the end of every frame): the parts are
    /// drawn on from the last tick by that, so that a lift moves with every frame at any frame rate and the walker it carries,
    /// whose view is drawn on the same way, does not slide on it.
    pub(crate) fn ahead_of_tick(&mut self, ahead: Option<(u32, f32)>) {
        self.ahead = ahead;
    }

    /// Say that the renderer's skinned pool was replaced by one that starts with the draws [`build`]
    /// appended: every placement stands where it was baked again, so the next [`pose`] places them
    /// all anew (a script's broken door would otherwise be drawn again).
    pub(crate) fn resent(&mut self) {
        self.resent = true;
    }

    /// Where placement `part` (the scene's static carried ones, then its animated ones) has its draws
    /// in the renderer's skinned pool: `(first, count)`.
    pub(crate) fn draw_range(&self, part: usize) -> Option<(usize, usize)> {
        self.parts.get(part).map(|p| (p.first, p.count))
    }

    /// How many placements are drawn.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.parts.len()
    }
}

/// The water surfaces of the placements a mover carries (T04-088): a water batch is drawn by its own pass at its own
/// instance matrices, so each water part of a carried placement is a batch of one instance that [`pose`] moves with
/// `Renderer::set_water_transform`. The refraction under the surface rides in the part's skinned draw.
#[derive(Clone, Debug, Default)]
pub(crate) struct CarriedWater {
    /// For each of the scene's static carried placements (`LevelScene::movable`'s `instances`), the numbers of its
    /// batches in the list given to `Renderer::set_water`.
    of_placement: Vec<Vec<usize>>,
}

/// The water batches of `scene`'s carried static placements, at the matrix each was baked with, to be appended to
/// the level's own at number `first` on (their instance 0).
///
/// # Errors
/// When a mesh cannot be uploaded.
pub(crate) fn build_water(
    renderer: &mut Renderer,
    scene: &LevelScene,
    textures: &[TextureHandle],
    first: usize,
) -> Result<(Vec<WaterBatch>, CarriedWater), String> {
    let mut batches = Vec::new();
    let mut of_placement = Vec::new();
    // One mesh per model part, however many placements use the model.
    let mut meshes: BTreeMap<(u32, usize), MeshHandle> = BTreeMap::new();
    for inst in &scene.movable.instances {
        let model = &scene.models[inst.model as usize];
        let mut numbers = Vec::new();
        for (p, part) in model.parts.iter().enumerate() {
            let material =
                &scene.materials[scene.part_material(inst.materials, p, part.material) as usize];
            let Some(look) = &material.water else {
                continue;
            };
            let mesh = match meshes.get(&(inst.model, p)) {
                Some(&m) => m,
                None => {
                    let zero;
                    let mask_uvs = match &part.mask_uvs {
                        Some(uvs) => uvs,
                        None => {
                            zero = vec![[0.0; 2]; part.mesh.vertices.len()];
                            &zero
                        }
                    };
                    let m = renderer
                        .create_layered_mesh(&part.mesh, mask_uvs)
                        .map_err(|e| format!("carried water of {}: {e}", model.name))?;
                    meshes.insert((inst.model, p), m);
                    m
                }
            };
            numbers.push(first + batches.len());
            batches.push(water_batch(
                mesh,
                look,
                part.mask_uvs.is_some(),
                textures,
                vec![inst.transform.matrix()],
            ));
        }
        of_placement.push(numbers);
    }
    Ok((batches, CarriedWater { of_placement }))
}

/// The layered ground parts of the placements a mover carries (T04-154: a cave's door, a bridge), as [`CarriedWater`]:
/// batches of one instance each that [`pose`] moves with `Renderer::set_layered_transform`.
#[derive(Clone, Debug, Default)]
pub(crate) struct CarriedLayered {
    /// For each of the scene's static carried placements, the numbers of its batches in the list given to
    /// `Renderer::set_layered`.
    of_placement: Vec<Vec<usize>>,
}

/// Whether part `p` of a carried placement is drawn as a layered batch of its own, and not by its skinned draw.
fn is_layered(scene: &LevelScene, inst: &Instance, p: usize, part: &ModelPart) -> bool {
    let material = scene.part_material(inst.materials, p, part.material) as usize;
    scene.materials[material].layered.is_some() && part.mask_uvs.is_some()
}

/// The layered batches of `scene`'s carried static placements, as [`build_water`] makes the water's.
///
/// # Errors
/// When a mesh cannot be uploaded.
pub(crate) fn build_layered(
    renderer: &mut Renderer,
    scene: &LevelScene,
    textures: &[TextureHandle],
    first: usize,
) -> Result<(Vec<LayeredBatch>, CarriedLayered), String> {
    let mut batches = Vec::new();
    let mut of_placement = Vec::new();
    let mut meshes: BTreeMap<(u32, usize), MeshHandle> = BTreeMap::new();
    for inst in &scene.movable.instances {
        let model = &scene.models[inst.model as usize];
        let lightmap = inst.lightmap.map(|t| textures[t as usize]);
        let mut numbers = Vec::new();
        for (p, part) in model.parts.iter().enumerate() {
            let material =
                &scene.materials[scene.part_material(inst.materials, p, part.material) as usize];
            let (Some(look), Some(mask_uvs)) = (&material.layered, &part.mask_uvs) else {
                continue;
            };
            let mesh = match meshes.get(&(inst.model, p)) {
                Some(&m) => m,
                None => {
                    let m = renderer
                        .create_layered_mesh(&part.mesh, mask_uvs)
                        .map_err(|e| format!("carried ground of {}: {e}", model.name))?;
                    meshes.insert((inst.model, p), m);
                    m
                }
            };
            numbers.push(first + batches.len());
            batches.push(layered_batch(
                mesh,
                look,
                textures,
                vec![inst.transform.matrix()],
                part_lightmap(lightmap, part.mesh.lightmap_uvs.is_some(), material),
            ));
        }
        of_placement.push(numbers);
    }
    Ok((batches, CarriedLayered { of_placement }))
}

/// Upload the meshes of `scene`'s detached placements and append one skinned draw per part of each to
/// `draws` (module docs), at the matrix each was baked with. Returns how they are laid out for [`pose`].
///
/// # Errors
/// When a mesh cannot be uploaded (the scene was validated, so this means a GPU problem).
pub(crate) fn build(
    renderer: &mut Renderer,
    scene: &LevelScene,
    textures: &[TextureHandle],
    draws: &mut Vec<SkinnedDraw>,
    (water, layered): (&CarriedWater, &CarriedLayered),
) -> Result<MoverDraws, String> {
    let mut out = MoverDraws::default();
    let one_bone_pose: Arc<[Mat4]> = [Mat4::IDENTITY].into();
    // One upload per model part, however many placements use the model.
    let mut static_meshes: BTreeMap<u32, Vec<SkinnedMeshHandle>> = BTreeMap::new();
    for (placement, inst) in scene.movable.instances.iter().enumerate() {
        let model = &scene.models[inst.model as usize];
        if let std::collections::btree_map::Entry::Vacant(e) = static_meshes.entry(inst.model) {
            let handles = model
                .parts
                .iter()
                .map(|p| {
                    // T04-084: with its second coordinates when its shade textures read them.
                    let uvs = second_uvs_of(scene, p);
                    let uvs = MeshUvs {
                        second: uvs.second || mask_uvs_of(scene, p),
                        third: uvs.third,
                    };
                    create_one_bone_mesh(renderer, p, uvs)
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("carried model {}: {e}", model.name))?;
            e.insert(handles);
        }
        let lightmap = inst.lightmap.map(|t| textures[t as usize]);
        let first = draws.len();
        for (p, (part, mesh)) in model
            .parts
            .iter()
            .zip(&static_meshes[&inst.model])
            .enumerate()
        {
            // T04-077: with the materials this placement's own values make.
            let material =
                &scene.materials[scene.part_material(inst.materials, p, part.material) as usize];
            // T04-088: the surface of a water part is a water batch that follows the placement
            // ([`CarriedWater`]); what is under it refracts in this draw, and with nothing to refract the draw
            // discards everything (it keeps the placement's draw numbering).
            let water_part = material.water.is_some();
            // T04-154: a layered ground is a batch of its own too ([`CarriedLayered`]).
            let elsewhere =
                water_part && material.refraction.is_none() || is_layered(scene, inst, p, part);
            draws.push(SkinnedDraw {
                mesh: *mesh,
                texture: material.base_texture.map(|t| textures[t as usize]),
                tint: material.base_color,
                alpha_cutoff: if elsewhere {
                    Some(f32::MAX)
                } else {
                    alpha_cutoff(material)
                },
                transform: inst.transform.matrix(),
                palette: Arc::clone(&one_bone_pose),
                bounds: part
                    .mesh
                    .bounds()
                    .unwrap_or_else(|| Aabb::new(Default::default(), Default::default())),
                lightmap: part_lightmap(lightmap, part.mesh.lightmap_uvs.is_some(), material),
                shade: shade_look(material, second_uvs_of(scene, part), |t| {
                    textures.get(t as usize).copied()
                }),
                passes: pass_looks(material, second_uvs_of(scene, part), |t| {
                    textures.get(t as usize).copied()
                }),
                refraction: if water_part {
                    material
                        .refraction
                        .as_ref()
                        .map(|r| refraction_look(r, mask_uvs_of(scene, part), textures))
                } else {
                    skinned_refraction(material, mask_uvs_of(scene, part), textures)
                },
            });
        }
        out.parts.push(PartDraws {
            first,
            count: model.parts.len(),
            animated: None,
            water: water
                .of_placement
                .get(placement)
                .cloned()
                .unwrap_or_default(),
            layered: layered
                .of_placement
                .get(placement)
                .cloned()
                .unwrap_or_default(),
        });
        out.last.push(inst.transform.matrix());
    }
    let mut animated_meshes: BTreeMap<u32, Vec<SkinnedMeshHandle>> = BTreeMap::new();
    for inst in &scene.movable.skinned_instances {
        let model = &scene.skinned_models[inst.model as usize];
        if let std::collections::btree_map::Entry::Vacant(e) = animated_meshes.entry(inst.model) {
            let handles = model
                .parts
                .iter()
                .map(|p| create_skinned_part_mesh(renderer, p))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("carried animated model {}: {e}", model.name))?;
            e.insert(handles);
        }
        let bounds = model
            .culling_bounds()
            .unwrap_or_else(|| Aabb::new(Default::default(), Default::default()));
        let palette: Arc<[Mat4]> = model.palette_of(&inst.animation, 0.0).into();
        let lightmap = inst.lightmap.map(|t| textures[t as usize]);
        let first = draws.len();
        for (p, (part, mesh)) in model
            .parts
            .iter()
            .zip(&animated_meshes[&inst.model])
            .enumerate()
        {
            let material =
                &scene.materials[scene.part_material(inst.materials, p, part.material) as usize];
            draws.push(SkinnedDraw {
                mesh: *mesh,
                texture: material.base_texture.map(|t| textures[t as usize]),
                tint: material.base_color,
                alpha_cutoff: alpha_cutoff(material),
                transform: inst.transform.matrix(),
                palette: palette.clone(),
                bounds,
                lightmap: part_lightmap(lightmap, part.mesh.lightmap_uvs.is_some(), material),
                shade: shade_look(material, skinned_part_uvs(part), |t| {
                    textures.get(t as usize).copied()
                }),
                passes: pass_looks(material, skinned_part_uvs(part), |t| {
                    textures.get(t as usize).copied()
                }),
                refraction: skinned_refraction(material, part.mask_uvs.is_some(), textures),
            });
        }
        out.parts.push(PartDraws {
            first,
            count: model.parts.len(),
            animated: Some((inst.model as usize, inst.animation)),
            water: Vec::new(),
            layered: Vec::new(),
        });
        out.last.push(inst.transform.matrix());
    }
    Ok(out)
}

/// Move every detached placement to where its mover has carried it (`GameplayWorld::mover_part_matrix`)
/// and pose the animated ones at `time`. Returns how many placements were moved this call. Does nothing
/// when the renderer's skinned pool is not (at least) the one [`build`] extended, or when `world` has taken
/// over no placements (`GameplayWorld::register_mover_parts` not called: they stay as baked).
///
/// # Errors
/// When the renderer refuses a matrix or a palette (a non-finite value or a pool mismatch).
pub(crate) fn pose(
    renderer: &mut Renderer,
    draws: &mut MoverDraws,
    scene: &LevelScene,
    world: &GameplayWorld,
    time: f32,
) -> Result<usize, String> {
    if world.mover_part_count() != draws.parts.len() {
        return Ok(0);
    }
    let mut moved = 0;
    for (i, part) in draws.parts.iter().enumerate() {
        if renderer.skinned_count() < part.first + part.count {
            return Ok(moved);
        }
        let matrix = world.mover_part_matrix(i);
        let matrix = match draws.ahead {
            Some((tick, seconds)) => {
                if draws.on.len() != draws.parts.len() {
                    draws.on.resize(draws.parts.len(), Ahead::default());
                }
                draws.on[i].show(matrix, tick, seconds * TICK_HZ as f32)
            }
            None => matrix,
        };
        if draws.resent || matrix != draws.last[i] {
            for draw in part.first..part.first + part.count {
                renderer
                    .set_skinned_transform(draw, matrix)
                    .map_err(|e| e.to_string())?;
            }
            for &batch in &part.water {
                renderer
                    .set_water_transform(batch, 0, matrix)
                    .map_err(|e| e.to_string())?;
            }
            for &batch in &part.layered {
                renderer
                    .set_layered_transform(batch, 0, matrix)
                    .map_err(|e| e.to_string())?;
            }
            draws.last[i] = matrix;
            moved += 1;
        }
        if let Some((model, player)) = &part.animated {
            let palette: Arc<[Mat4]> = scene.skinned_models[*model].palette_of(player, time).into();
            for draw in part.first..part.first + part.count {
                renderer
                    .set_bone_palette_shared(draw, &palette)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    draws.resent = false;
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_render_api::scene_data::MeshVertex;

    #[test]
    fn a_static_mesh_becomes_a_one_bone_mesh_that_validates() {
        let mesh = MeshData {
            vertices: (0..3)
                .map(|i| MeshVertex {
                    position: [i as f32, 0.0, 0.0],
                    normal: [0.0, 1.0, 0.0],
                    uv: [0.0, 0.0],
                })
                .collect(),
            indices: vec![0, 1, 2],
            lightmap_uvs: Some(vec![[0.0, 0.0]; 3]),
            tangents: None,
        };
        let skinned = one_bone(&mesh);
        skinned.validate().unwrap();
        assert_eq!(skinned.inverse_bind, vec![Mat4::IDENTITY]);
        assert!(skinned.vertices.iter().all(|v| v.weights[0] == 1.0));
        assert_eq!(skinned.lightmap_uvs, mesh.lightmap_uvs);
    }

    /// Data-gated (roadmap T07-059): across the campaign, what the data parents to a mover leaves the
    /// baked set (and so the static collision), every one of those placements finds its entity, and
    /// they move once the movers play.
    #[test]
    fn the_campaigns_mover_children_leave_the_baked_set_and_move() {
        use crate::level_session::GameData;
        use ss2_world::collision::build_static;
        let dir = ss2_testkit::require_game_data!();
        let game = GameData::open(&dir).unwrap();
        let (mut levels_with, mut detached, mut statics, mut skinned) = (0, 0, 0, 0);
        let (mut colliding, mut matched, mut moved) = (0, 0, 0);
        let mut expected_carried = 0;
        for level in game.levels() {
            let Ok(bytes) = game.vfs().read(&level.wld) else {
                continue;
            };
            let records = ss2_sim::wld_records::world_records(&bytes).unwrap();
            // T09-081: the placements a script hides are set apart too (they are not carried).
            let carried = ss2_game::entities::mover_child_serials(&records);
            let mut serials = carried.clone();
            serials.extend(ss2_game::entities::macro_hidden_serials(
                &bytes,
                &records,
                Some(game.vfs()),
            ));
            let scene = game.load(level, &mut |_| {}).unwrap();
            // Nothing a mover carries is left in the baked lists, and nothing else was taken.
            for inst in &scene.instances {
                assert!(
                    !inst.entity.is_some_and(|e| serials.contains(&e)),
                    "{}",
                    level.id
                );
            }
            for inst in &scene.skinned_instances {
                assert!(
                    !inst.entity.is_some_and(|e| serials.contains(&e)),
                    "{}",
                    level.id
                );
            }
            for inst in scene
                .movable
                .instances
                .iter()
                .map(|i| i.entity)
                .chain(scene.movable.skinned_instances.iter().map(|i| i.entity))
            {
                assert!(inst.is_some_and(|e| serials.contains(&e)), "{}", level.id);
            }
            scene.validate().unwrap();
            build_static(&scene).unwrap();
            if scene.movable.is_empty() {
                continue;
            }
            levels_with += 1;
            detached += scene.movable.len();
            statics += scene.movable.instances.len();
            skinned += scene.movable.skinned_instances.len();
            let mut world = GameplayWorld::new();
            world.spawn_level(&bytes).unwrap();
            world.register_mover_parts(&scene);
            assert_eq!(world.mover_part_count(), scene.movable.len());
            matched += world.mover_parts_carried();
            expected_carried += scene
                .movable
                .instances
                .iter()
                .map(|i| i.entity)
                .chain(scene.movable.skinned_instances.iter().map(|i| i.entity))
                .filter(|e| e.is_some_and(|e| carried.contains(&e)))
                .count();
            colliding += world.colliders().len();
            let baked: Vec<Mat4> = scene
                .movable
                .instances
                .iter()
                .map(|i| i.transform.matrix())
                .chain(
                    scene
                        .movable
                        .skinned_instances
                        .iter()
                        .map(|i| i.transform.matrix()),
                )
                .collect();
            world.play_all_movers(7.5);
            moved += (0..baked.len())
                .filter(|&i| world.mover_part_matrix(i) != baked[i])
                .count();
        }
        eprintln!(
            "T07-059: {detached} mover children moved out of the baked set in {levels_with}              levels ({statics} static, {skinned} animated); {matched} found their entity, {colliding}              collide as moving boxes, {moved} had moved after 7.5 s of play"
        );
        assert!(detached > 0 && matched > 0 && moved > 0);
        assert_eq!(
            matched, expected_carried,
            "every placement a mover carries finds its entity"
        );
    }

    /// A carried placement is drawn from the skinned pool, leaves the static batches, and shows at its
    /// moved place once its mover has moved (headless GPU test; skips without an adapter).
    #[test]
    fn a_carried_placement_is_drawn_where_its_mover_has_carried_it() {
        let _gpu = crate::test_frames::gpu_guard();
        use ss2_render::RenderError;
        use ss2_sim::{Record, Transform};
        let mut renderer = match Renderer::new_offscreen((160, 90)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        // The 1 m high step of the test room is carried by a mover that lifts it 6 m.
        let mut room = LevelScene::test_room();
        room.instances[6].entity = Some(50);
        let records = [
            Record {
                placement: Some(Transform::from_translation([0.0; 3])),
                ..Record::new(1, "SAnimatedMoverEntity")
            },
            Record {
                parent: Some(1),
                placement: Some(Transform::from_translation([-3.0, 0.5, -3.0])),
                ..Record::new(2, "CStaticModelEntity")
            }
            .member("CEntity", "1", ss2_sim::RecordValue::Int(50)),
        ];
        assert_eq!(
            room.detach_entities(&ss2_game::entities::mover_child_serials(&records)),
            1
        );
        let mut uploaded = crate::level_session::upload(&mut renderer, &room).unwrap();
        assert_eq!(uploaded.report.mover_parts, 1);
        assert_eq!(uploaded.report.instances, room.instances.len());
        assert_eq!(uploaded.movers.len(), 1);
        assert_eq!(renderer.skinned_count(), 1, "one part, one skinned draw");
        let camera = crate::level_session::start_camera(&room);
        let sky = crate::level_session::SKY;
        let shot = |renderer: &mut Renderer| {
            renderer
                .render_world_to_image(&camera, None, sky)
                .unwrap()
                .pixels
        };
        let before = shot(&mut renderer);

        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&records);
        let mover = report.entities[0].1.unwrap();
        world.register_mover_parts(&room);
        // Not moved yet: nothing to do, the picture is the same.
        assert_eq!(
            pose(&mut renderer, &mut uploaded.movers, &room, &world, 0.0),
            Ok(0)
        );
        assert_eq!(shot(&mut renderer), before);
        // A one-second lift of 6 m with the mover's own envelope.
        world.set_mover_envelope(mover, lift_6m());
        world.mover_play(mover, 1.0);
        world.think_mechanisms(1.0);
        assert_eq!(
            pose(&mut renderer, &mut uploaded.movers, &room, &world, 0.0),
            Ok(1)
        );
        let after = shot(&mut renderer);
        assert_ne!(after, before, "the step is drawn somewhere else");
        // Posing again with the mover at rest moves nothing.
        assert_eq!(
            pose(&mut renderer, &mut uploaded.movers, &room, &world, 0.0),
            Ok(0)
        );
        // The app sends the pool again when a puppet spawns or dies: the placement is put back where
        // it had got to, not left at the matrix it was baked with.
        renderer.set_skinned(uploaded.base_skinned.clone()).unwrap();
        uploaded.movers.resent();
        assert_eq!(
            pose(&mut renderer, &mut uploaded.movers, &room, &world, 0.0),
            Ok(1)
        );
        assert_eq!(shot(&mut renderer), after);
    }

    /// T04-154: a layered ground part looks on a mover exactly as it does standing in the level (it was the first
    /// layer's texture alone, stretched once over the part), and goes where the mover goes.
    #[test]
    fn a_carried_layered_part_looks_as_it_does_in_the_level_and_moves() {
        use ss2_render::RenderError;
        use ss2_render_api::scene_data::{LayeredMaterial, MaterialData, MaterialLayer};
        use ss2_sim::{Record, Transform};
        let _gpu = crate::test_frames::gpu_guard();
        let mut renderer = match Renderer::new_offscreen((160, 90)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        // The step of the test room, of a model of its own: two layers through a mask, tiled.
        let mut room = LevelScene::test_room();
        let layer = |texture, colour, tiles| {
            Some(MaterialLayer {
                texture,
                colour,
                uv: [tiles, tiles, 0.0, 0.0],
            })
        };
        let mut model = room.models[0].clone();
        model.parts[0].material = room.materials.len() as u32;
        model.parts[0].mask_uvs = Some(model.parts[0].mesh.vertices.iter().map(|v| v.uv).collect());
        room.materials.push(MaterialData {
            base_texture: Some(0),
            layered: Some(LayeredMaterial {
                mask: 0,
                mask_uv: [1.0, 1.0, 0.0, 0.0],
                layers: [
                    layer(0, [0.5, 0.1, 0.1, 1.0], 4.0),
                    layer(0, [0.1, 0.5, 0.1, 1.0], 3.0),
                    None,
                    None,
                    None,
                ],
                turns: [0.0, 0.0],
                shades: [None, None],
                animation: None,
            }),
            ..MaterialData::FALLBACK
        });
        room.instances[6].model = room.models.len() as u32;
        room.instances[6].entity = Some(50);
        room.models.push(model);
        room.validate().unwrap();
        let camera = crate::level_session::start_camera(&room);
        let shot = |renderer: &mut Renderer| {
            renderer
                .render_world_to_image(&camera, None, crate::level_session::SKY)
                .unwrap()
                .pixels
        };
        crate::level_session::upload(&mut renderer, &room).unwrap();
        let standing = shot(&mut renderer);

        let records = [
            Record {
                placement: Some(Transform::from_translation([0.0; 3])),
                ..Record::new(1, "SAnimatedMoverEntity")
            },
            Record {
                parent: Some(1),
                placement: Some(Transform::from_translation([-3.0, 0.5, -3.0])),
                ..Record::new(2, "CStaticModelEntity")
            }
            .member("CEntity", "1", ss2_sim::RecordValue::Int(50)),
        ];
        assert_eq!(
            room.detach_entities(&ss2_game::entities::mover_child_serials(&records)),
            1
        );
        let mut uploaded = crate::level_session::upload(&mut renderer, &room).unwrap();
        assert_eq!(uploaded.report.layered, 1);
        assert!(
            shot(&mut renderer) == standing,
            "carried, it looks as in the level"
        );
        let mut world = GameplayWorld::new();
        let mover = world.spawn_records(&records).entities[0].1.unwrap();
        world.register_mover_parts(&room);
        world.set_mover_envelope(mover, lift_6m());
        world.mover_play(mover, 1.0);
        world.think_mechanisms(1.0);
        assert_eq!(
            pose(&mut renderer, &mut uploaded.movers, &room, &world, 0.0),
            Ok(1)
        );
        assert!(shot(&mut renderer) != standing, "it went with its mover");
        assert!(
            renderer
                .set_layered_transform(1, 0, Mat4::IDENTITY)
                .is_err(),
            "no such batch"
        );
        assert!(
            renderer
                .set_layered_transform(0, 0, Mat4::from_translation(ss2_core::math::Vec3::NAN))
                .is_err()
        );
    }

    fn lift_6m() -> ss2_format_ans::Animation {
        use ss2_format_ans::{Animation, Key, RotationTrack, TranslationTrack};
        let key3 = |frame, value| Key { frame, value };
        Animation {
            name: "Up".into(),
            first_frame: 0,
            last_frame: 30,
            seconds_per_frame: 1.0 / 30.0,
            fps: 30.0,
            translations: vec![TranslationTrack {
                target: "AnimatedMover".into(),
                target_id: 1,
                inverse_bone_length: 0.0,
                keys: vec![key3(0, [0.0, 0.0, 0.0]), key3(30, [0.0, 6.0, 0.0])],
            }],
            rotations: vec![RotationTrack {
                target: "AnimatedMover".into(),
                target_id: 1,
                keys: vec![
                    Key {
                        frame: 0,
                        value: [0.0, 0.0, 0.0, 1.0],
                    },
                    Key {
                        frame: 30,
                        value: [0.0, 0.0, 0.0, 1.0],
                    },
                ],
            }],
            scalars: Vec::new(),
            events: Vec::new(),
        }
    }
}
