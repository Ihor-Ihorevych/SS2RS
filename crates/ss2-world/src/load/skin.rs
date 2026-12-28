//! Animated models (T04-044, RFC 0013 amendment 8): a model's skeleton, skinned surfaces and animations turned into
//! the format-free skinning types of `ss2_render_api::skinning` and [`SkinnedModelData`]. The rules are in the
//! parent module's documentation, "Animated models".

use std::collections::{BTreeMap, BTreeSet};

use ss2_format_ans::{AnimSet, Animation};
use ss2_format_bmf::Surface;
use ss2_format_skl::SkeletonLod;
use ss2_format_wld::QueuedAnimation;
use ss2_render_api::skinning::{
    BoneTransform, MeshShape, SkeletonBone, SkeletonData, SkinnedMeshData, SkinnedVertex,
};

use crate::scene::{
    AnimKey, AnimationPlayer, BoneTrack, SkeletalAnimation, SkinnedModelData, SkinnedPart,
};

/// The format-free skeleton of one skeleton level of detail, with its bone names (`docs/re/skl.md`; names bind the
/// animation tracks, `docs/re/ans.md` reader invariant 3).
///
/// # Errors
/// Why it cannot be used (no bones, more than `MAX_BONES`, a non-finite transform).
pub(super) fn skeleton_data(lod: &SkeletonLod) -> Result<SkeletonData, String> {
    let bones = lod
        .bones()
        .iter()
        .map(|b| SkeletonBone {
            id: b.id,
            parent: b.parent,
            rest: BoneTransform::new(b.local_rotation, b.local_translation),
            inverse_bind: b.inverse_bind,
        })
        .collect();
    SkeletonData::new(bones)
        .and_then(|s| s.with_bone_names(lod.bones().iter().map(|b| b.name.clone())))
        .map_err(|e| e.to_string())
}

/// `skeleton` with a channel for every shape of `surfaces` that an animation of `sets` moves (T04-166; `docs/re/mdl.md`,
/// "Morph shapes in models"); `None` when there is none. A shape that no animation names, or that all keep at 0, never
/// shows and gets no channel; an absolute one gets none either, no animation of the retail data names any.
///
/// # Errors
/// Why the skeleton cannot take them: it has no room left.
pub(super) fn with_shapes<'a>(
    skeleton: &SkeletonData,
    surfaces: impl IntoIterator<Item = &'a Surface>,
    sets: &[AnimSet],
) -> Result<Option<SkeletonData>, String> {
    let mut names: Vec<&str> = Vec::new();
    for shape in surfaces.into_iter().flat_map(|s| &s.morphs) {
        if shape.relative && !names.contains(&shape.name.as_str()) {
            names.push(&shape.name);
        }
    }
    if names.is_empty() {
        return Ok(None);
    }
    let shown: BTreeSet<&str> = (sets.iter().flat_map(|s| &s.animations))
        .flat_map(|a| &a.scalars)
        .filter(|t| t.keys.iter().any(|k| k.value != 0.0))
        .map(|t| t.target.as_str())
        .collect();
    names.retain(|n| shown.contains(n));
    if names.is_empty() {
        return Ok(None);
    }
    let skeleton = skeleton.clone().with_channels(names);
    skeleton.map(Some).map_err(|e| e.to_string())
}

/// `animation` bound to `skeleton` by bone name; `None` if it has a frame rate that is not positive, a last frame
/// before its first, or no track that names a bone of `skeleton`.
///
/// Key times are seconds since the first frame (`(frame - first) / fps`) and one pass lasts the frame count
/// `last - first + 1` over the frame rate (`docs/re/ans.md`, "Duration and looping": the loop wraps by the frame
/// count). Tracks whose name is no bone are skipped; of two tracks for one bone the later wins; a scalar track is that
/// of the channel of its name, if the skeleton has one ([`with_shapes`]).
pub(super) fn bind_animation(
    animation: &Animation,
    skeleton: &SkeletonData,
) -> Option<SkeletalAnimation> {
    let fps = animation.fps;
    let first = i64::from(animation.first_frame);
    let frames = i64::from(animation.last_frame) - first + 1;
    if !(fps.is_finite() && fps > 0.0) || frames < 1 {
        return None;
    }
    let time = |frame: i32| (i64::from(frame) - first) as f32 / fps;
    let mut tracks: BTreeMap<usize, BoneTrack> = BTreeMap::new();
    for t in &animation.translations {
        if let Some(bone) = skeleton.index_of_name(&t.target) {
            let scale = retarget_scale(t.inverse_bone_length, skeleton, bone);
            entry(&mut tracks, bone).translations = t
                .keys
                .iter()
                .map(|k| AnimKey {
                    time: time(k.frame),
                    value: k.value.map(|c| c * scale),
                })
                .collect();
        }
    }
    for t in &animation.rotations {
        if let Some(bone) = skeleton.index_of_name(&t.target) {
            entry(&mut tracks, bone).rotations = t
                .keys
                .iter()
                .map(|k| AnimKey {
                    time: time(k.frame),
                    value: k.value,
                })
                .collect();
        }
    }
    for t in &animation.scalars {
        if let Some(channel) = skeleton.channel_of_name(&t.target) {
            entry(&mut tracks, channel).translations = t
                .keys
                .iter()
                .map(|k| AnimKey {
                    time: time(k.frame),
                    value: [k.value, 0.0, 0.0],
                })
                .collect();
        }
    }
    if tracks.is_empty() {
        return None;
    }
    Some(SkeletalAnimation {
        name: animation.name.clone(),
        duration: frames as f32 / fps,
        tracks: tracks.into_values().collect(),
    })
}

/// How much a translation track's keys are scaled on `skeleton`'s `bone` (T09-228): the track's
/// `inverse_bone_length` (`docs/re/ans.md`, member `len`: the reciprocal of the bone's length in
/// the skeleton the animation was made on) times the bone's own length here. The engine poses a
/// skeleton with these scaled keys, so an animation shared by skeletons of different sizes (the
/// adult Simbas' biped clips on the Simba child) keeps each one's proportions; on the skeleton it
/// was made for the scale is 1. The bone's length is its parent offset's (`docs/re/skl.md`,
/// member 6: the length of its rest translation, 1 when that is zero). A track whose `len` is not
/// a positive number is left as it is.
#[must_use]
pub fn retarget_scale(inverse_bone_length: f32, skeleton: &SkeletonData, bone: usize) -> f32 {
    if !(inverse_bone_length.is_finite() && inverse_bone_length > 0.0) {
        return 1.0;
    }
    let Some(rest) = skeleton.bones().get(bone).map(|b| b.rest.translation) else {
        return 1.0;
    };
    let length = rest.length();
    let length = if length > 0.0 { length } else { 1.0 };
    inverse_bone_length * length
}

/// The track of `bone` in `tracks`, added empty if it has none yet.
fn entry(tracks: &mut BTreeMap<usize, BoneTrack>, bone: usize) -> &mut BoneTrack {
    tracks.entry(bone).or_insert_with(|| BoneTrack {
        bone: u32::try_from(bone).unwrap_or(u32::MAX),
        ..BoneTrack::default()
    })
}

/// Every animation of `sets` (in host order, then set order) bound to `skeleton`, and the one to play
/// ([`default_animation`]).
pub(super) fn bind_animations<'a>(
    sets: impl IntoIterator<Item = &'a AnimSet>,
    skeleton: &SkeletonData,
) -> (Vec<SkeletalAnimation>, u32) {
    let bones = skeleton.bones().len();
    // A clip of shapes alone (a villager's eyelids, T09-900) stands behind the others, so that no name a clip is
    // looked for by finds it first: nobody stands or walks in it.
    let (mut animations, shapes): (Vec<_>, Vec<_>) = sets
        .into_iter()
        .flat_map(|s| &s.animations)
        .filter_map(|a| bind_animation(a, skeleton))
        .partition(|a| a.tracks.iter().any(|t| (t.bone as usize) < bones));
    let default = default_animation(animations.iter().map(|a| a.name.as_str()));
    if !animations.is_empty() {
        animations.extend(shapes);
    }
    (animations, u32::try_from(default).unwrap_or(0))
}

/// The player a placement of `model` starts with (T09-275): the `configured` animation looped, else what the
/// level's animation queue holds for it, looped or played once; an empty queue stands still. Where neither says
/// anything usable (no queue stored, or a queued name the model does not have), the model's own guess
/// ([`SkinnedModelData::default_player`]).
pub(super) fn placed_player(
    model: &SkinnedModelData,
    configured: &str,
    queued: &QueuedAnimation,
) -> AnimationPlayer {
    let index = |name: &str| {
        model
            .animations
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(name))
            .and_then(|i| u32::try_from(i).ok())
    };
    if let Some(i) = index(configured) {
        return AnimationPlayer::looping(i, 0.0);
    }
    match queued {
        QueuedAnimation::Nothing => AnimationPlayer::held(model.default_animation),
        QueuedAnimation::Unknown => model.default_player(),
        QueuedAnimation::Clip { name, looping } => match index(name) {
            Some(i) if *looping => AnimationPlayer::looping(i, 0.0),
            Some(i) => AnimationPlayer::once(i, 0.0),
            None => model.default_player(),
        },
    }
}

/// The animation a placement plays where the level's queue does not say, of animations named `names` in order: the first named exactly `idle`, else the
/// first whose name contains `idle`, else the first named `default` (all ignoring case), else the first. The exact
/// match comes first, as in `ss2-app`'s `puppet_render::resolve_clip`, so a model with both `CrouchIdle` and `Idle`
/// stands rather than crouches. The specs do not say what the
/// original plays on a placed model, so this is a choice: idle loops are what a level shows at rest; mechanisms
/// (doors, lifts) whose only animations are actions fall back to the first one, and the placement's player holds
/// its first frame rather than looping it (`crate::scene::SkinnedModelData::default_player`, T04-048).
pub(super) fn default_animation<'a>(names: impl Iterator<Item = &'a str> + Clone) -> usize {
    names
        .clone()
        .position(|n| n.eq_ignore_ascii_case("idle"))
        .or_else(|| {
            names
                .clone()
                .position(|n| n.to_ascii_lowercase().contains("idle"))
        })
        .or_else(|| {
            names
                .clone()
                .position(|n| n.eq_ignore_ascii_case("default"))
        })
        .unwrap_or(0)
}

/// Whether `surface` is skinned: it has bone weights, bone indices and a non-empty palette (`docs/re/bmf.md`,
/// "Skinning").
pub(super) fn is_skinned(surface: &Surface) -> bool {
    surface.bone_weights.is_some()
        && surface.bone_indices.is_some()
        && !surface.bone_palette.is_empty()
}

/// For each palette slot of `surface`, the index of its bone in `skeleton`. A palette entry is an `IDENT` of the file
/// the mesh was read from, so it names its bone through that file's own identifier table, `idents` (the same rule
/// as an animation track's target, `docs/re/ans.md`, "Target ids"): a standalone `.bmf` numbers its identifiers
/// alphabetically, so its ids are no bone ids of a skeleton from another file. An entry whose name is a bone of
/// `skeleton` is that bone; otherwise the entry is taken as a bone id of the skeleton's first level of detail
/// (`docs/re/mdl.md`, "Bone palettes in models": a mesh embedded with its skeleton shares one identifier table, where
/// both readings agree). An entry that is neither is "no bone" (reader invariant 4), `None`.
fn palette_joints(
    surface: &Surface,
    skeleton: &SkeletonData,
    idents: &[String],
) -> Vec<Option<u16>> {
    surface
        .bone_palette
        .iter()
        .map(|id| {
            let by_name = usize::try_from(*id)
                .ok()
                .and_then(|i| idents.get(i))
                .and_then(|name| skeleton.index_of_name(name));
            by_name
                .or_else(|| u32::try_from(*id).ok().and_then(|id| skeleton.index_of(id)))
                .and_then(|i| u16::try_from(i).ok())
        })
        .collect()
}

/// The tangent of vertex `i` of `surface` (T04-083; unit, with the bitangent's sign); zeros when it has none.
pub(super) fn tangent_of(surface: &Surface, i: usize) -> [f32; 4] {
    surface
        .tangents
        .as_ref()
        .and_then(|t| t.get(i))
        .copied()
        .filter(|t| t.iter().all(|c| c.is_finite()) && t[3].abs() > 0.5)
        .unwrap_or([0.0; 4])
}

/// Append one surface to a skinned `mesh` (whose bone list is `skeleton`'s), with the base UVs from the stream of map
/// id `uv_map` (else the first) and, when `lightmap_stream` names one, that position's stream as the lightmap UVs
/// (the loader's module docs, "Lightmaps": the same rule as a static mesh's). Weights are the stored bytes over 255
/// (the renderer normalises them); a weight whose palette slot is no bone of the skeleton, or a surface without
/// skinning, gets weight 0, so such vertices stay at their bind position. Returns how many weights were dropped for
/// want of a bone. `idents` is the identifier table of the file the mesh was read from ([`palette_joints`]). The
/// shapes of the surface that have a channel in `skeleton` become the mesh's ([`with_shapes`]).
pub(super) fn append_skinned_surface(
    mesh: &mut SkinnedMeshData,
    surface: &Surface,
    uv_map: Option<u32>,
    lightmap_stream: Option<usize>,
    skeleton: &SkeletonData,
    idents: &[String],
) -> usize {
    let base = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
    let joints = if is_skinned(surface) {
        palette_joints(surface, skeleton, idents)
    } else {
        Vec::new()
    };
    if let Some(k) = lightmap_stream {
        let lightmap = surface.uv_sets.get(k);
        let uvs = mesh
            .lightmap_uvs
            .get_or_insert_with(|| vec![[0.0, 0.0]; mesh.vertices.len()]);
        uvs.extend((0..surface.positions.len()).map(|i| {
            lightmap
                .and_then(|u| u.get(i))
                .copied()
                .filter(|u| u.iter().all(|c| c.is_finite()))
                .unwrap_or([0.0, 0.0])
        }));
    }
    let uvs = surface.uv_sets.get(super::base_uv_stream(surface, uv_map));
    let mut dropped = 0;
    for (i, position) in surface.positions.iter().enumerate() {
        let normal = surface
            .normals
            .get(i)
            .copied()
            .filter(|n| n.iter().all(|c| c.is_finite()))
            .unwrap_or([0.0, 1.0, 0.0]);
        let uv = uvs
            .and_then(|u| u.get(i))
            .copied()
            .filter(|u| u.iter().all(|c| c.is_finite()))
            .unwrap_or([0.0, 0.0]);
        let mut vertex = SkinnedVertex {
            position: *position,
            normal,
            uv,
            joints: [0; 4],
            weights: [0.0; 4],
            tangent: tangent_of(surface, i),
        };
        if !joints.is_empty()
            && let (Some(w), Some(j)) = (
                surface.bone_weights.as_ref().and_then(|w| w.get(i)),
                surface.bone_indices.as_ref().and_then(|j| j.get(i)),
            )
        {
            for k in 0..4 {
                if w[k] == 0 {
                    continue;
                }
                match joints.get(usize::from(j[k])).copied().flatten() {
                    Some(joint) => {
                        vertex.joints[k] = joint;
                        vertex.weights[k] = f32::from(w[k]) / 255.0;
                    }
                    None => dropped += 1,
                }
            }
        }
        mesh.vertices.push(vertex);
    }
    mesh.indices
        .extend(surface.indices.iter().map(|i| base + u32::from(*i)));
    append_shapes(mesh, surface, base, skeleton);
    dropped
}

/// Append the shapes of a surface whose vertices start at `base` in `mesh`: a name is one shape of the mesh, whichever
/// of its surfaces have it.
fn append_shapes(
    mesh: &mut SkinnedMeshData,
    surface: &Surface,
    base: u32,
    skeleton: &SkeletonData,
) {
    for morph in surface.morphs.iter().filter(|m| m.relative) {
        let channel = (skeleton.channel_of_name(&morph.name)).and_then(|c| u32::try_from(c).ok());
        let Some(channel) = channel else {
            continue;
        };
        let at = (mesh.shapes.iter().position(|s| s.channel == channel)).unwrap_or_else(|| {
            mesh.shapes.push(MeshShape {
                channel,
                ..MeshShape::default()
            });
            mesh.shapes.len() - 1
        });
        let shape = &mut mesh.shapes[at];
        let moves = morph.positions.iter().zip(&morph.normals);
        for (vertex, (position, normal)) in morph.vertices.iter().zip(moves) {
            if position.iter().chain(normal).all(|c| c.is_finite()) {
                shape.vertices.push(base + vertex);
                shape.positions.push(*position);
                shape.normals.push(*normal);
            }
        }
    }
}

/// The skinned parts of one level of detail's `surfaces`, one per material: `materials_of(i)` gives what surface `i` is
/// drawn with, its own material first and then those laid over it (T04-154), each with the UV maps of the part's
/// coordinates ([`SkinnedPart::mask_uvs`], [`SkinnedPart::third_uvs`]). With `lightmap_stream`, every part also gets lightmap UVs from that stream
/// (the loader's module docs, "Lightmaps"; chosen by `lightmap::choose`, the same rule as a static mesh's). Parts
/// that are empty or fail validation are left out (their errors returned). `idents` is the identifier table of the
/// file `surfaces` were read from: palette entries name their bones through it ([`palette_joints`]).
pub(super) fn skinned_parts(
    surfaces: &[Surface],
    skeleton: &SkeletonData,
    idents: &[String],
    lightmap_stream: Option<&super::LightStream>,
    mut materials_of: impl FnMut(usize) -> Vec<super::Drawn>,
) -> (Vec<SkinnedPart>, Vec<String>, usize) {
    let mut parts: Vec<SkinnedPart> = Vec::new();
    let mut part_of: BTreeMap<u32, usize> = BTreeMap::new();
    let mut dropped = 0;
    let drawn = surfaces.iter().enumerate().flat_map(|(i, surface)| {
        let of_surface = materials_of(i).into_iter().enumerate();
        of_surface.map(move |(nth, drawn)| (surface, nth, drawn))
    });
    for (surface, nth, drawn) in drawn {
        let super::Drawn {
            material,
            uv_map,
            second,
            third,
            ..
        } = drawn;
        let p = *part_of.entry(material).or_insert_with(|| {
            parts.push(SkinnedPart {
                mesh: SkinnedMeshData {
                    vertices: Vec::new(),
                    indices: Vec::new(),
                    inverse_bind: skeleton.inverse_binds(),
                    lightmap_uvs: None,
                    shapes: Vec::new(),
                },
                material,
                mask_uvs: None,
                third_uvs: None,
            });
            parts.len() - 1
        });
        // A shade texture on a second UV map (T04-072): every surface of the part shares its material, so they stay in
        // step with the vertices.
        if let Some(map) = second {
            let uvs = parts[p].mask_uvs.get_or_insert_with(Vec::new);
            super::append_uv_stream(uvs, surface, Some(map));
        }
        // A shade texture on a third UV map (T04-086), kept in step the same way.
        if let Some(map) = third {
            let uvs = parts[p].third_uvs.get_or_insert_with(Vec::new);
            super::append_uv_stream(uvs, surface, Some(map));
        }
        let missing = append_skinned_surface(
            &mut parts[p].mesh,
            surface,
            uv_map,
            // A surface without the stream still gets lightmap UVs (zeros), in step with the vertices.
            lightmap_stream.map(|s| s.of(surface).unwrap_or(usize::MAX)),
            skeleton,
            idents,
        );
        // Counted once for a surface drawn in several parts.
        dropped += if nth == 0 { missing } else { 0 };
    }
    let mut kept = Vec::with_capacity(parts.len());
    let mut left_out = Vec::new();
    for part in parts {
        match part.mesh.validate() {
            Ok(()) if !part.mesh.indices.is_empty() => kept.push(part),
            Ok(()) => {}
            Err(e) => left_out.push(e.to_string()),
        }
    }
    (kept, left_out, dropped)
}

#[cfg(test)]
mod tests {
    use ss2_core::math::{Mat4, Quat, Vec3};
    use ss2_format_ans::{Key, RotationTrack, ScalarTrack, TranslationTrack};
    use ss2_format_bmf::{MaterialRef, MorphShape};

    use super::*;

    /// One material on these UV maps.
    fn on(
        material: u32,
        uv_map: Option<u32>,
        second: Option<u32>,
        third: Option<u32>,
    ) -> Vec<super::super::Drawn> {
        vec![super::super::Drawn {
            material,
            uv_map,
            second,
            third,
            rest: Vec::new(),
        }]
    }

    fn skeleton() -> SkeletonData {
        SkeletonData::new(vec![
            SkeletonBone::at_rest(1, None, BoneTransform::IDENTITY, Mat4::IDENTITY),
            SkeletonBone::at_rest(
                2,
                Some(1),
                BoneTransform::new(Quat::IDENTITY, Vec3::Y),
                Mat4::from_translation(-Vec3::Y),
            ),
        ])
        .unwrap()
        .with_bone_names(["Root", "Tip"])
        .unwrap()
    }

    fn animation(name: &str, targets: &[&str]) -> Animation {
        Animation {
            name: name.to_string(),
            first_frame: 10,
            last_frame: 40,
            seconds_per_frame: 1.0 / 30.0,
            fps: 30.0,
            translations: targets
                .iter()
                .map(|t| TranslationTrack {
                    target: (*t).to_string(),
                    target_id: 99,
                    inverse_bone_length: 1.0,
                    keys: vec![
                        Key {
                            frame: 10,
                            value: [0.0, 1.0, 0.0],
                        },
                        Key {
                            frame: 40,
                            value: [0.0, 2.0, 0.0],
                        },
                    ],
                })
                .collect(),
            rotations: targets
                .iter()
                .map(|t| RotationTrack {
                    target: (*t).to_string(),
                    target_id: 99,
                    keys: vec![Key {
                        frame: 25,
                        value: [0.0, 0.0, 0.0, 1.0],
                    }],
                })
                .collect(),
            scalars: Vec::new(),
            events: Vec::new(),
        }
    }

    #[test]
    fn translations_are_scaled_to_the_posed_skeletons_bone_length() {
        // Made on a skeleton whose tip bone was 2 m long (`len` 0.5); here it is 1 m long: the
        // keys are halved. The root's rest translation is zero, so its length counts as 1.
        let s = skeleton();
        let mut anim = animation("Walk", &["Tip", "Root"]);
        anim.translations[0].inverse_bone_length = 0.5;
        anim.translations[1].inverse_bone_length = 0.25;
        let bound = bind_animation(&anim, &s).unwrap();
        let tip = bound.tracks.iter().find(|t| t.bone == 1).unwrap();
        assert_eq!(tip.translations[1].value, [0.0, 1.0, 0.0]);
        let root = bound.tracks.iter().find(|t| t.bone == 0).unwrap();
        assert_eq!(root.translations[1].value, [0.0, 0.5, 0.0]);
        // A `len` that is no positive number leaves the keys as they are.
        assert_eq!(retarget_scale(0.0, &s, 1), 1.0);
        assert_eq!(retarget_scale(f32::NAN, &s, 1), 1.0);
    }

    #[test]
    fn tracks_bind_by_name_with_times_from_the_first_frame() {
        let s = skeleton();
        let bound = bind_animation(&animation("Walk", &["Tip", "L_Hand"]), &s).unwrap();
        assert_eq!(bound.name, "Walk");
        // 31 frames at 30 per second: the loop wraps by the frame count.
        assert!((bound.duration - 31.0 / 30.0).abs() < 1e-6);
        assert_eq!(bound.tracks.len(), 1, "L_Hand is no bone");
        let t = &bound.tracks[0];
        assert_eq!(t.bone, 1);
        assert_eq!(t.translations[0].time, 0.0);
        assert!((t.translations[1].time - 1.0).abs() < 1e-6);
        assert!((t.rotations[0].time - 0.5).abs() < 1e-6);
        // Halfway, the tip is half way from 1 to 2 up.
        let pose = bound.local_pose(&s, 0.5);
        assert!((pose[1].translation.y - 1.5).abs() < 1e-5);
        assert_eq!(pose[0], s.rest_pose()[0]);
        // Nothing binds, or a bad frame rate: no animation.
        assert!(bind_animation(&animation("Other", &["Nope"]), &s).is_none());
        let mut bad = animation("Walk", &["Tip"]);
        bad.fps = 0.0;
        assert!(bind_animation(&bad, &s).is_none());
        bad.fps = 30.0;
        bad.last_frame = 5;
        assert!(bind_animation(&bad, &s).is_none());
    }

    #[test]
    fn idle_then_default_then_the_first_is_played() {
        assert_eq!(default_animation(["Open", "Close"].into_iter()), 0);
        assert_eq!(
            default_animation(["Open", "Default", "Idle_01"].into_iter()),
            2
        );
        assert_eq!(default_animation(["Open", "DEFAULT"].into_iter()), 1);
        assert_eq!(default_animation(["Run", "crouchidle"].into_iter()), 1);
        // An exact `Idle` wins over an earlier name that only contains it.
        assert_eq!(
            default_animation(["Run", "CrouchIdle", "Idle", "Idle01"].into_iter()),
            2
        );
        let sets = [AnimSet {
            name: "Animations".to_string(),
            animations: vec![
                animation("Open", &["Tip"]),
                animation("Unbound_Idle", &["Nope"]),
                animation("Idle_01", &["Root"]),
            ],
        }];
        let (bound, default) = bind_animations(&sets, &skeleton());
        assert_eq!(bound.len(), 2, "the unbound idle is dropped");
        assert_eq!(bound[default as usize].name, "Idle_01");
    }

    fn surface(palette: Vec<i64>) -> Surface {
        Surface {
            indices: vec![0, 1, 2],
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            tangents: None,
            uv_sets: vec![vec![[0.0; 2]; 3]],
            uv_map_ids: vec![0],
            uv_map_names: Vec::new(),
            bone_weights: Some(vec![[255, 0, 0, 0], [128, 127, 0, 0], [0, 0, 0, 0]]),
            bone_indices: Some(vec![[0, 0, 0, 0], [0, 1, 0, 0], [1, 0, 0, 0]]),
            bone_palette: palette,
            material: MaterialRef::None,
            name: String::new(),
            master: None,
            morphs: Vec::new(),
            broken_morphs: Vec::new(),
        }
    }

    fn morph(name: &str, relative: bool, vertex: u32) -> MorphShape {
        MorphShape {
            name: name.to_string(),
            relative,
            vertices: vec![vertex],
            positions: vec![[0.0, 0.5, 0.0]],
            normals: vec![[1.0, 0.0, 0.0]],
        }
    }

    /// `Tip` stands still; the scalar track `name` goes from the first value over the second (after half a second) to
    /// the third (after a second).
    fn shaping(clip: &str, name: &str, values: [f32; 3]) -> Animation {
        Animation {
            scalars: vec![ScalarTrack {
                target: name.to_string(),
                target_id: 104,
                keys: [10, 25, 40]
                    .into_iter()
                    .zip(values)
                    .map(|(frame, value)| Key { frame, value })
                    .collect(),
            }],
            ..animation(clip, &["Tip"])
        }
    }

    fn set(animations: Vec<Animation>) -> [AnimSet; 1] {
        [AnimSet {
            name: "Animations".to_string(),
            animations,
        }]
    }

    #[test]
    fn a_shape_that_an_animation_moves_is_a_channel_and_no_other() {
        let mut face = surface(vec![2]);
        face.morphs = vec![
            morph("morph.Never", true, 0),
            morph("morph.Blink", true, 1),
            morph("morph.Unnamed", true, 1),
            morph("morph.Absolute", false, 1),
        ];
        let sets = set(vec![
            shaping("Idle", "morph.Never", [0.0; 3]),
            shaping("Idle_Blink", "morph.Blink", [0.0, 1.0, 0.0]),
            shaping("Other", "morph.Absolute", [1.0; 3]),
            shaping("Another", "morph.OfAnotherMesh", [1.0; 3]),
        ]);
        let plain = skeleton();
        let s = with_shapes(&plain, [&face], &sets).unwrap().unwrap();
        assert_eq!((s.bones().len(), s.pose_len()), (2, 3));
        assert_eq!(s.channel_of_name("morph.Blink"), Some(2));
        // Nothing to add: the skeleton stays as it is, for every model without shapes and for one that shows none.
        assert_eq!(
            with_shapes(&plain, [&surface(vec![2])], &sets).unwrap(),
            None
        );
        assert_eq!(with_shapes(&plain, [&face], &sets[..0]).unwrap(), None);
    }

    #[test]
    fn a_scalar_track_moves_the_shape_of_its_name_with_the_bones() {
        let mut face = surface(vec![2]);
        face.morphs = vec![morph("morph.Blink", true, 1)];
        // Two surfaces of one material are one part: the second's vertices come after the first's.
        let surfaces = [face.clone(), face];
        let sets = set(vec![shaping("Idle", "morph.Blink", [0.0, 1.0, 0.0])]);
        let s = with_shapes(&skeleton(), &surfaces, &sets).unwrap().unwrap();
        let (animations, _) = bind_animations(&sets, &s);
        let (parts, left_out, _) =
            skinned_parts(&surfaces, &s, &[], None, |_| on(0, None, None, None));
        assert!(left_out.is_empty(), "{left_out:?}");
        let mesh = &parts[0].mesh;
        assert_eq!(mesh.shapes.len(), 1, "one shape of the mesh");
        assert_eq!(mesh.shapes[0].vertices, [1, 4]);
        let raised = |time: f32| {
            let local = animations[0].local_pose(&s, time);
            let shaped = mesh.shaped(&s.model_transforms(&local).unwrap());
            let up = |i: usize| shaped[i].position[1] - mesh.vertices[i].position[1];
            assert_eq!(up(0), 0.0, "no vertex of the shape");
            assert!((up(1) - up(4)).abs() < 1e-6, "both surfaces");
            up(1)
        };
        assert_eq!(raised(0.0), 0.0);
        assert!((raised(0.25) - 0.25).abs() < 1e-5, "half of it");
        assert!((raised(0.5) - 0.5).abs() < 1e-5, "the whole shape");
        assert!((raised(0.75) - 0.25).abs() < 1e-5, "on its way back");
        // Without the channel the track has nothing to move, as before.
        let (without, _) = bind_animations(&sets, &skeleton());
        assert_eq!(without[0].tracks.len(), 1);
        let (parts, _, _) = skinned_parts(&surfaces, &skeleton(), &[], None, |_| {
            on(0, None, None, None)
        });
        assert!(parts[0].mesh.shapes.is_empty());
    }

    /// T09-900: the villagers' blinking clips have no bone, and their names contain "idle".
    #[test]
    fn a_clip_of_shapes_alone_is_bound_behind_the_others() {
        let mut face = surface(vec![2]);
        face.morphs = vec![morph("morph.Blink", true, 1)];
        let sets = set(vec![
            Animation {
                rotations: Vec::new(),
                translations: Vec::new(),
                ..shaping("NPC_BlinkIdle", "morph.Blink", [0.0, 1.0, 0.0])
            },
            animation("Walk", &["Tip"]),
            animation("Stand_Idle", &["Tip"]),
        ]);
        let names = |s: &SkeletonData| {
            let (animations, default) = bind_animations(&sets, s);
            let names: Vec<String> = animations.into_iter().map(|a| a.name).collect();
            (names, default)
        };
        let with = with_shapes(&skeleton(), [&face], &sets).unwrap().unwrap();
        let all = ["Walk", "Stand_Idle", "NPC_BlinkIdle"].map(String::from);
        assert_eq!(
            names(&with),
            (all.to_vec(), 1),
            "it is not what one stands in"
        );
        // A model without the shape has no use for it, and one with nothing else is not animated.
        assert_eq!(names(&skeleton()), (all[..2].to_vec(), 1));
        let (alone, _) = bind_animations([&set(vec![sets[0].animations[0].clone()])[0]], &with);
        assert!(alone.is_empty());
    }

    #[test]
    fn palette_slots_become_skeleton_bones_and_unknown_ids_weigh_nothing() {
        let s = skeleton();
        // Palette slot 0 is bone id 2 (index 1), slot 1 is bone id 9: no bone.
        let (parts, left_out, dropped) =
            skinned_parts(&[surface(vec![2, 9])], &s, &[], None, |_| {
                on(3, None, None, None)
            });
        assert!(left_out.is_empty());
        assert_eq!(dropped, 1);
        let mesh = &parts[0].mesh;
        assert_eq!(parts[0].material, 3);
        assert_eq!(mesh.inverse_bind, s.inverse_binds());
        assert_eq!(mesh.vertices[0].joints[0], 1);
        assert!((mesh.vertices[0].weights[0] - 1.0).abs() < 1e-6);
        // The weight on the unknown bone is dropped; the other stays on bone index 1.
        assert_eq!(mesh.vertices[1].joints[..2], [1, 0]);
        assert_eq!(mesh.vertices[1].weights[1], 0.0);
        assert_eq!(mesh.vertices[2].weights, [0.0; 4], "unweighted stays put");
        // A surface without skinning is carried unweighted.
        let mut plain = surface(Vec::new());
        plain.bone_weights = None;
        assert!(!is_skinned(&plain));
        let (parts, _, dropped) =
            skinned_parts(&[plain], &s, &[], None, |_| on(0, None, None, None));
        assert_eq!(dropped, 0);
        assert!(parts[0].mesh.vertices.iter().all(|v| v.weights == [0.0; 4]));
    }

    #[test]
    fn palette_entries_name_their_bones_through_the_mesh_file_s_own_identifiers() {
        // A standalone `.bmf`'s identifier table is its own (here alphabetical): entry 1 is "Tip" and entry 2 is
        // "Root", the reverse of the skeleton's bone ids (Root = 1, Tip = 2). Entry 3 names no bone and is no bone
        // id either.
        let s = skeleton();
        let idents: Vec<String> = ["", "Tip", "Root", "Elsewhere"]
            .iter()
            .map(|n| (*n).to_string())
            .collect();
        let mut surf = surface(vec![1, 2, 3]);
        surf.bone_weights = Some(vec![[255, 0, 0, 0]; 3]);
        surf.bone_indices = Some(vec![[0, 0, 0, 0], [1, 0, 0, 0], [2, 0, 0, 0]]);
        let (parts, _, dropped) =
            skinned_parts(&[surf], &s, &idents, None, |_| on(0, None, None, None));
        let v = &parts[0].mesh.vertices;
        // Slot 0 = identifier 1 = "Tip": bone index 1, not bone id 1 ("Root", index 0).
        assert_eq!((v[0].joints[0], v[0].weights[0]), (1, 1.0));
        // Slot 1 = identifier 2 = "Root": bone index 0, not bone id 2 ("Tip", index 1).
        assert_eq!((v[1].joints[0], v[1].weights[0]), (0, 1.0));
        // Slot 2 = identifier 3: no bone by name, and bone id 3 is none either.
        assert_eq!(v[2].weights, [0.0; 4]);
        assert_eq!(dropped, 1);
        // Without an identifier table (or a name that is no bone), entries are bone ids, as before.
        let mut surf = surface(vec![1, 2]);
        surf.bone_weights = Some(vec![[255, 0, 0, 0]; 3]);
        surf.bone_indices = Some(vec![[0, 0, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0]]);
        let (parts, _, _) = skinned_parts(&[surf], &s, &[], None, |_| on(0, None, None, None));
        assert_eq!(parts[0].mesh.vertices[0].joints[0], 0);
        assert_eq!(parts[0].mesh.vertices[1].joints[0], 1);
    }

    #[test]
    fn a_lightmap_stream_gives_every_part_lightmap_uvs_at_that_position() {
        let s = skeleton();
        let mut two_streams = surface(vec![2]);
        // Slot 0 is the base colour UVs, slot 1 the lightmap's.
        two_streams
            .uv_sets
            .push(vec![[0.1, 0.2], [0.3, 0.4], [0.5, 0.6]]);
        // Without a chosen stream, no lightmap UVs at all.
        let (parts, _, _) = skinned_parts(&[two_streams.clone()], &s, &[], None, |_| {
            on(0, Some(0), None, None)
        });
        assert_eq!(parts[0].mesh.lightmap_uvs, None);
        // With one, every vertex gets slot 1's coordinates, independent of the base-colour UV map.
        let (parts, _, _) = skinned_parts(
            &[two_streams],
            &s,
            &[],
            Some(&super::super::LightStream::At(1)),
            |_| on(0, Some(0), None, None),
        );
        assert_eq!(
            parts[0].mesh.lightmap_uvs,
            Some(vec![[0.1, 0.2], [0.3, 0.4], [0.5, 0.6]])
        );
        assert_eq!(parts[0].mesh.vertices[0].uv, [0.0, 0.0], "slot 0, as named");
    }

    /// T09-441: a base texture asking for a map id the surface does not declare is read on the first stream that
    /// holds coordinates, not on an all-zero first one (the big spider's body).
    #[test]
    fn a_missing_uv_map_id_takes_the_first_stream_with_coordinates() {
        let s = skeleton();
        let real = vec![[0.1, 0.2], [0.3, 0.4], [0.5, 0.6]];
        let mut body = surface(vec![2]);
        body.uv_sets = vec![vec![[0.0; 2]; 3], real.clone()];
        body.uv_map_ids = vec![3, 4];
        let mut legs = body.clone();
        legs.uv_sets = vec![real.clone(), vec![[0.0; 2]; 3]];
        for (surf, id, want) in [
            (&body, Some(1), 1),
            (&legs, Some(1), 0),
            (&body, Some(3), 0),
            (&body, Some(4), 1),
        ] {
            let (parts, _, _) = skinned_parts(std::slice::from_ref(surf), &s, &[], None, |_| {
                on(0, id, None, None)
            });
            let expect: Vec<[f32; 2]> = surf.uv_sets[want].clone();
            let got: Vec<[f32; 2]> = parts[0].mesh.vertices.iter().map(|v| v.uv).collect();
            assert_eq!(got, expect, "map {id:?}");
        }
    }

    /// T04-072: a part whose shade texture is on a second UV map carries that map's coordinates, one per vertex.
    #[test]
    fn a_second_uv_map_gives_the_part_its_second_coordinates() {
        let s = skeleton();
        let mut two_streams = surface(vec![2]);
        two_streams
            .uv_sets
            .push(vec![[0.1, 0.2], [0.3, 0.4], [0.5, 0.6]]);
        two_streams.uv_map_ids = vec![8, 6];
        let (parts, _, _) = skinned_parts(&[two_streams.clone()], &s, &[], None, |_| {
            on(0, Some(8), Some(6), None)
        });
        assert_eq!(
            parts[0].mask_uvs,
            Some(vec![[0.1, 0.2], [0.3, 0.4], [0.5, 0.6]])
        );
        let (parts, _, _) = skinned_parts(&[two_streams], &s, &[], None, |_| {
            on(0, Some(8), None, None)
        });
        assert_eq!(parts[0].mask_uvs, None);
    }

    /// T09-275: a placement plays what the level says for it, not what its clips' names suggest.
    #[test]
    fn a_placement_plays_what_the_level_says() {
        let mut model = crate::scene::test_skinned_bar();
        let mut action = model.animations[0].clone();
        action.name = "Action".into();
        model.animations.push(action);
        model.animations[0].name = "Idle".into();
        model.default_animation = 0;
        let queued = |name: &str, looping| QueuedAnimation::Clip {
            name: name.into(),
            looping,
        };
        assert_eq!(
            placed_player(&model, "Action", &QueuedAnimation::Nothing),
            AnimationPlayer::looping(1, 0.0),
            "the configured animation starts although nothing is queued"
        );
        assert_eq!(
            placed_player(&model, "Gone", &queued("action", true)),
            AnimationPlayer::looping(1, 0.0),
            "a configured name the model lacks leaves the queue's"
        );
        assert_eq!(
            placed_player(&model, "", &queued("action", true)),
            AnimationPlayer::looping(1, 0.0),
            "an action the level loops is looped"
        );
        assert_eq!(
            placed_player(&model, "", &queued("Action", false)),
            AnimationPlayer::once(1, 0.0)
        );
        assert_eq!(
            placed_player(&model, "", &QueuedAnimation::Nothing),
            AnimationPlayer::held(0),
            "an empty queue stands still, idle clip or not"
        );
        for unknown in [QueuedAnimation::Unknown, queued("Gone", true)] {
            assert_eq!(placed_player(&model, "", &unknown), model.default_player());
        }
    }
}
