//! GPU tests of the skinned path of the world pass (T04-006): a procedural two-bone bar bent by its palette, the bind
//! pose against the static path, and refused palettes. Every picture is made in code. They need a GPU adapter (a
//! software one is fine) and skip with a message when there is none; each takes `gpu_test_guard`.

use std::f32::consts::FRAC_PI_2;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_render_api::scene_data::{MeshData, MeshVertex, SceneLight, SceneLightKind, TextureData};
use ss2_render_api::skinning::{
    BoneTransform, MeshShape, SkeletonBone, SkeletonData, SkinnedMeshData, SkinnedVertex,
};
use ss2_render_api::{Aabb, Camera};
use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{ImageRgba8, RenderError, Renderer, SkinnedDraw, SkinnedMeshHandle, WorldBatch};

const SKY: Color = Color([0.2, 0.4, 0.6, 1.0]);
const SKY_PX: [u8; 4] = [51, 102, 153, 255];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const RED_PX: [u8; 4] = [255, 0, 0, 255];
const SIZE: (u32, u32) = (128, 128);
/// How far in front of the camera the bar stands.
const DEPTH: f32 = -3.0;

fn offscreen() -> Option<Renderer> {
    match Renderer::new_offscreen(SIZE) {
        Ok(r) => Some(r),
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            None
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    }
}

/// The pixel of `img` that the world point `p` projects to with the default camera.
fn at(img: &ImageRgba8, p: Vec3) -> [u8; 4] {
    let clip =
        Camera::default().view_projection(img.width as f32 / img.height as f32) * p.extend(1.0);
    let ndc = clip.truncate() / clip.w;
    let x = ((ndc.x + 1.0) / 2.0 * img.width as f32) as u32;
    let y = ((1.0 - ndc.y) / 2.0 * img.height as f32) as u32;
    let i = ((y * img.width + x) * 4) as usize;
    img.pixels[i..i + 4].try_into().unwrap()
}

fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
}

/// Two bones: a root at y = -1 and a child (the joint) at the origin; inverse binds are the rest pose's inverses.
fn skeleton() -> SkeletonData {
    SkeletonData::new(vec![
        SkeletonBone::at_rest(
            1,
            None,
            BoneTransform::new(Quat::IDENTITY, -Vec3::Y),
            Mat4::from_translation(Vec3::Y),
        ),
        SkeletonBone::at_rest(
            2,
            Some(1),
            BoneTransform::new(Quat::IDENTITY, Vec3::Y),
            Mat4::IDENTITY,
        ),
    ])
    .unwrap()
}

/// A bar 0.4 wide facing +Z: the lower square (y -1..0) on the root, the upper one (y 0..1) on the child.
fn bar() -> (Vec<SkinnedVertex>, Vec<u32>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (bone, y0) in [(0u16, -1.0f32), (1, 0.0)] {
        let base = u32::try_from(vertices.len()).unwrap();
        for (x, y) in [(-0.2, y0), (0.2, y0), (0.2, y0 + 1.0), (-0.2, y0 + 1.0)] {
            vertices.push(SkinnedVertex {
                position: [x, y, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.5, 0.5],
                joints: [bone, 0, 0, 0],
                weights: [1.0, 0.0, 0.0, 0.0],
                tangent: [0.0; 4],
            });
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (vertices, indices)
}

fn skinned_bar(s: &SkeletonData) -> SkinnedMeshData {
    let (vertices, indices) = bar();
    SkinnedMeshData {
        vertices,
        indices,
        inverse_bind: s.inverse_binds(),
        lightmap_uvs: None,
        shapes: Vec::new(),
    }
}

fn draw(mesh: SkinnedMeshHandle, palette: Vec<Mat4>) -> SkinnedDraw {
    SkinnedDraw {
        mesh,
        texture: None,
        tint: RED,
        alpha_cutoff: None,
        transform: Mat4::from_translation(Vec3::new(0.0, 0.0, DEPTH)),
        palette: palette.into(),
        // Generous: these tests are not about culling (T04-048), so the bar must never be culled by it.
        bounds: Aabb::new(Vec3::splat(-10.0), Vec3::splat(10.0)),
        lightmap: None,
        shade: None,
        passes: Vec::new(),
        refraction: None,
    }
}

fn point(x: f32, y: f32) -> Vec3 {
    Vec3::new(x, y, DEPTH)
}

#[test]
fn a_two_bone_bar_bends_where_its_palette_says() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let s = skeleton();
    let mesh = r.create_skinned_mesh(&skinned_bar(&s)).unwrap();
    let rest = s.model_transforms(&s.rest_pose()).unwrap();
    r.set_skinned(vec![draw(mesh, rest)]).unwrap();
    assert_eq!(r.skinned_count(), 1);
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(close(at(&img, point(0.0, -0.6)), RED_PX), "the lower half");
    assert!(
        close(at(&img, point(0.0, 0.6)), RED_PX),
        "the upper half, upright"
    );
    assert_eq!(at(&img, point(-0.6, 0.1)), SKY_PX);

    // Bend the child 90 degrees about +Z: the upper half now points along -X; the lower half stays.
    let bent = s.pose_from_tracks([], [(2, Quat::from_rotation_z(FRAC_PI_2).to_array())]);
    r.set_bone_palette(0, &s.model_transforms(&bent).unwrap())
        .unwrap();
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(
        close(at(&img, point(0.0, -0.6)), RED_PX),
        "the lower half stays"
    );
    assert_eq!(at(&img, point(0.0, 0.6)), SKY_PX, "the upper half has left");
    assert!(
        close(at(&img, point(-0.6, 0.1)), RED_PX),
        "{:?}",
        at(&img, point(-0.6, 0.1))
    );

    // Moving the instance moves everything.
    r.set_skinned_transform(0, Mat4::from_translation(Vec3::new(1.0, 0.0, DEPTH)))
        .unwrap();
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(close(at(&img, point(1.0, -0.6)), RED_PX));
    assert_eq!(at(&img, point(0.0, -0.6)), SKY_PX);
}

/// T04-166: a shape of a mesh shows as far as its channel says, for each draw on its own, and a draw that shows none is
/// the picture of the mesh without shapes, from the mesh's own vertices.
#[test]
fn a_shape_shows_as_far_as_the_pose_says() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let s = skeleton().with_channels(["Wide"]).unwrap();
    let pose = |wide: f32| {
        let mut local = s.rest_pose();
        local[2].translation.x = wide;
        s.model_transforms(&local).unwrap()
    };
    let plain = r.create_skinned_mesh(&skinned_bar(&s)).unwrap();
    // The right corners of the upper half go 0.8 to the right.
    let shaped = r
        .create_skinned_mesh(&SkinnedMeshData {
            shapes: vec![MeshShape {
                channel: 2,
                vertices: vec![6, 5],
                positions: vec![[0.8, 0.0, 0.0]; 2],
                normals: vec![[0.0; 3]; 2],
            }],
            ..skinned_bar(&s)
        })
        .unwrap();
    let shot = |r: &mut Renderer| {
        r.render_world_to_image(&Camera::default(), None, SKY)
            .unwrap()
    };
    r.set_skinned(vec![draw(plain, pose(0.0))]).unwrap();
    let without = shot(&mut r);
    r.set_skinned(vec![draw(shaped, pose(0.0))]).unwrap();
    assert!(shot(&mut r).pixels == without.pixels, "at rest");
    assert_eq!(r.shaped_draws(), 0, "from the mesh's own vertices");

    let red = |img: &ImageRgba8, x: f32, y: f32| close(at(img, point(x, y)), RED_PX);
    r.set_bone_palette(0, &pose(1.0)).unwrap();
    let img = shot(&mut r);
    assert!(red(&img, 0.0, 0.6) && red(&img, 0.9, 0.6), "the whole way");
    assert!(red(&img, 0.0, -0.6) && !red(&img, 0.4, -0.6), "only there");
    assert_eq!(r.shaped_draws(), 1);
    r.set_bone_palette(0, &pose(0.5)).unwrap();
    let img = shot(&mut r);
    assert!(red(&img, 0.5, 0.6) && !red(&img, 0.9, 0.6), "half of it");
    r.set_bone_palette(0, &pose(0.0)).unwrap();
    assert!(shot(&mut r).pixels == without.pixels, "gone again");
    assert_eq!(r.shaped_draws(), 0);

    // Two draws of one mesh, each in its own shape.
    let left = SkinnedDraw {
        transform: Mat4::from_translation(Vec3::new(-0.9, 0.0, DEPTH)),
        ..draw(shaped, pose(0.0))
    };
    r.set_skinned(vec![left, draw(shaped, pose(1.0))]).unwrap();
    let img = shot(&mut r);
    assert!(
        red(&img, -0.9, 0.6) && !red(&img, -0.5, 0.6),
        "the left one"
    );
    assert!(red(&img, 0.9, 0.6), "the right one");
    assert_eq!(r.shaped_draws(), 1);
}

#[test]
fn the_bind_pose_matches_the_static_path() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let (vertices, indices) = bar();
    let static_mesh = r
        .create_mesh(&MeshData {
            vertices: vertices
                .iter()
                .map(|v| MeshVertex {
                    position: v.position,
                    normal: v.normal,
                    uv: v.uv,
                })
                .collect(),
            indices,
            lightmap_uvs: None,
            tangents: None,
        })
        .unwrap();
    let transform =
        Mat4::from_rotation_translation(Quat::from_rotation_y(0.4), Vec3::new(0.2, 0.1, DEPTH));
    r.set_world(vec![WorldBatch {
        mesh: static_mesh,
        texture: None,
        tint: RED,
        alpha_cutoff: None,
        instances: vec![transform],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
    let static_img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    r.set_world(Vec::new()).unwrap();

    let s = skeleton();
    let mesh = r.create_skinned_mesh(&skinned_bar(&s)).unwrap();
    let rest = s.model_transforms(&s.rest_pose()).unwrap();
    r.set_skinned(vec![SkinnedDraw {
        transform,
        ..draw(mesh, rest)
    }])
    .unwrap();
    let skinned_img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    let differing = static_img
        .pixels
        .chunks(4)
        .zip(skinned_img.pixels.chunks(4))
        .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 1))
        .count();
    assert_eq!(differing, 0, "pixels that differ from the static path");
    assert!(
        static_img
            .pixels
            .chunks(4)
            .any(|p| p[0] > 200 && p[1] < 10 && p[2] < 10),
        "the bar is drawn at all (turned, so lit a little less than fully)"
    );
}

/// T04-047: a lit animated placement, in the bind pose, matches what a lit static placement of the same mesh draws
/// (`vs_skinned` samples its own lightmap exactly like `vs_main`'s full-bright path).
#[test]
fn a_lit_skinned_draw_in_the_bind_pose_matches_the_static_path() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    // Every vertex samples the same texel: a uniform lightmap is enough to show the skinned path reads it at all,
    // and a white tint with no base texture makes the drawn colour exactly twice the lightmap's (RFC 0013 amendment 18).
    let lightmap_uvs = vec![[0.5, 0.5]; bar().0.len()];
    let lightmap = r
        .create_texture(&TextureData::solid([0, 100, 0, 255]))
        .unwrap();
    let transform =
        Mat4::from_rotation_translation(Quat::from_rotation_y(0.4), Vec3::new(0.2, 0.1, DEPTH));
    let white = [1.0, 1.0, 1.0, 1.0];

    let (vertices, indices) = bar();
    let static_mesh = r
        .create_mesh(&MeshData {
            vertices: vertices
                .iter()
                .map(|v| MeshVertex {
                    position: v.position,
                    normal: v.normal,
                    uv: v.uv,
                })
                .collect(),
            indices,
            lightmap_uvs: Some(lightmap_uvs.clone()),
            tangents: None,
        })
        .unwrap();
    r.set_world(vec![WorldBatch {
        mesh: static_mesh,
        texture: None,
        tint: white,
        alpha_cutoff: None,
        instances: vec![transform],
        lightmap: Some(lightmap),
        shade: None,
        passes: Vec::new(),
    }])
    .unwrap();
    let static_img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    r.set_world(Vec::new()).unwrap();

    let s = skeleton();
    let mesh = r
        .create_skinned_mesh(&SkinnedMeshData {
            lightmap_uvs: Some(lightmap_uvs),
            ..skinned_bar(&s)
        })
        .unwrap();
    let rest = s.model_transforms(&s.rest_pose()).unwrap();
    r.set_skinned(vec![SkinnedDraw {
        transform,
        tint: white,
        lightmap: Some(lightmap),
        ..draw(mesh, rest)
    }])
    .unwrap();
    let skinned_img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();

    let differing = static_img
        .pixels
        .chunks(4)
        .zip(skinned_img.pixels.chunks(4))
        .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 1))
        .count();
    assert_eq!(differing, 0, "pixels that differ from the static path");
    assert!(
        static_img
            .pixels
            .chunks(4)
            .any(|p| close([p[0], p[1], p[2], p[3]], [0, 200, 0, 255])),
        "the bar is drawn full bright with its lightmap, not the flat light"
    );
}

#[test]
fn bad_palettes_and_stale_handles_are_refused() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let s = skeleton();
    let mesh = r.create_skinned_mesh(&skinned_bar(&s)).unwrap();
    let rest = s.model_transforms(&s.rest_pose()).unwrap();
    assert!(
        r.set_skinned(vec![draw(mesh, rest[..1].to_vec())]).is_err(),
        "short"
    );
    assert!(
        r.set_skinned(vec![draw(mesh, vec![Mat4::IDENTITY; 3])])
            .is_err(),
        "long"
    );
    let mut nan = rest.clone();
    nan[1] = Mat4::from_cols_array(&[f32::NAN; 16]);
    assert!(r.set_skinned(vec![draw(mesh, nan.clone())]).is_err(), "NaN");
    assert_eq!(r.skinned_count(), 0, "nothing changed");

    r.set_skinned(vec![draw(mesh, rest.clone())]).unwrap();
    assert!(r.set_bone_palette(0, &rest[..1]).is_err());
    assert!(r.set_bone_palette(0, &nan).is_err());
    assert!(r.set_bone_palette(1, &rest).is_err(), "no instance 1");
    assert!(
        r.set_skinned_transform(0, Mat4::from_cols_array(&[f32::INFINITY; 16]))
            .is_err()
    );
    r.set_bone_palette(0, &rest).unwrap();

    let mut bad = skinned_bar(&s);
    bad.vertices[0].joints[0] = 5;
    assert!(
        r.create_skinned_mesh(&bad).is_err(),
        "a joint outside the bones"
    );
    let empty = SkinnedMeshData {
        indices: Vec::new(),
        ..skinned_bar(&s)
    };
    assert!(r.create_skinned_mesh(&empty).is_err(), "no triangles");

    r.clear_world();
    assert_eq!(r.skinned_count(), 0);
    assert!(
        r.set_bone_palette(0, &rest).is_err(),
        "dropped with the world"
    );
    assert!(
        r.set_skinned(vec![draw(mesh, rest)]).is_err(),
        "a stale mesh"
    );
}

/// T04-072: a skinned mesh made with second coordinates reads a shade texture flagged for them there (a black texel
/// and a mid grey one side by side: all on the black one darkens the bar, all on the grey one leaves it white), and a
/// draw flagging one on a mesh without them is refused.
#[test]
fn a_skinned_shade_texture_is_read_on_the_mesh_s_second_coordinates() {
    use ss2_render_api::particles::ParticleBlend;
    use ss2_render_api::scene_data::{ShadeMaterial, TexelFormat};
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let s = skeleton();
    let shade = r
        .create_texture(&TextureData {
            width: 2,
            height: 1,
            format: TexelFormat::Rgba8,
            mips: vec![vec![0, 0, 0, 255, 128, 128, 128, 255]],
            repeat_u: true,
            repeat_v: true,
            border: false,
            cube: false,
        })
        .unwrap();
    let look = crate::ShadeLook {
        colour: [0.5, 0.5, 0.5, 1.0],
        full_bright: true,
        blend: ParticleBlend::Opaque,
        base_uv: ShadeMaterial::IDENTITY_UV,
        shades: [
            Some(crate::LayerTexture {
                texture: shade,
                colour: [0.5; 4],
                uv: [1.0, 1.0, 0.0, 0.0],
            }),
            None,
            None,
        ],
        add: None,
        second_uv: [true, false, false, false],
        third_uv: [false; 4],
        one_sided: false,
        layers: None,
        animation: None,
    };
    let rest = s.model_transforms(&s.rest_pose()).unwrap();
    let bar = skinned_bar(&s);
    for (u, want) in [(0.25, [0, 0, 0, 255]), (0.75, [255, 255, 255, 255])] {
        let mesh = r
            .create_skinned_mesh_with_second_uvs(&bar, &vec![[u, 0.5]; bar.vertices.len()])
            .unwrap();
        r.set_skinned(vec![SkinnedDraw {
            tint: [1.0; 4],
            shade: Some(look.clone()),
            ..draw(mesh, rest.clone())
        }])
        .unwrap();
        let img = r
            .render_world_to_image(&Camera::default(), None, SKY)
            .unwrap();
        for p in [point(0.0, -0.5), point(0.0, 0.5)] {
            let got = at(&img, p);
            assert!(
                got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3),
                "u {u}: {got:?}"
            );
        }
    }
    let plain = r.create_skinned_mesh(&bar).unwrap();
    let flagged = SkinnedDraw {
        shade: Some(look),
        ..draw(plain, rest)
    };
    assert!(r.set_skinned(vec![flagged]).is_err());
}

/// T09-279: the whole list is given again when one draw of it comes or goes (a puppet dies, a body is gone). The
/// draws already held keep their objects, and are drawn as fresh ones would be.
#[test]
fn a_draw_held_from_the_last_set_is_not_built_again() {
    let _gpu = gpu_test_guard();
    let (Some(mut r), Some(mut fresh)) = (offscreen(), offscreen()) else {
        return;
    };
    // A sun from the camera's side, so that the draws are lit for where they stand.
    let sun = || SceneLight {
        colour: 0x80_8080,
        ambient: 0x20_2020,
        dark: false,
        intensity: 1.0,
        rotation: Quat::from_rotation_y(0.7),
        position: Vec3::ZERO,
        kind: SceneLightKind::Directional {
            min: Vec3::splat(-100.0),
            max: Vec3::splat(100.0),
            shadow: None,
        },
    };
    let s = skeleton();
    let rest = s.model_transforms(&s.rest_pose()).unwrap();
    let mut pose = s.rest_pose();
    pose[1].rotation = Quat::from_rotation_z(FRAC_PI_2);
    let bent = s.model_transforms(&pose).unwrap();
    let placed = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, DEPTH));
    let bar_at = |mesh, x: f32, tint: [f32; 4], palette: &[Mat4]| SkinnedDraw {
        transform: placed(x),
        tint,
        ..draw(mesh, palette.to_vec())
    };
    let white = [1.0, 1.0, 1.0, 1.0];

    r.set_lights(Some(vec![sun()])).unwrap();
    let mesh = r.create_skinned_mesh(&skinned_bar(&s)).unwrap();
    r.set_skinned(vec![
        bar_at(mesh, -0.7, white, &rest),
        bar_at(mesh, 0.0, RED, &rest),
    ])
    .unwrap();
    assert_eq!(r.skinned_built(), 2);
    r.render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();

    // The first goes, the second moves and bends, a third of another look comes.
    let green = [0.0, 1.0, 0.0, 1.0];
    let next = |mesh| {
        vec![
            bar_at(mesh, -0.5, RED, &bent),
            bar_at(mesh, 0.7, green, &rest),
        ]
    };
    r.set_skinned(next(mesh)).unwrap();
    assert_eq!(r.skinned_built(), 3, "only the new one is built");
    assert_eq!(r.skinned_count(), 2);
    let kept = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();

    fresh.set_lights(Some(vec![sun()])).unwrap();
    let mesh = fresh.create_skinned_mesh(&skinned_bar(&s)).unwrap();
    fresh.set_skinned(next(mesh)).unwrap();
    let new = fresh
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(kept.pixels == new.pixels, "drawn as fresh draws are");
    assert!(
        !close(at(&kept, point(-0.5, -0.6)), SKY_PX),
        "the moved bar"
    );
    assert!(!close(at(&kept, point(0.7, 0.6)), SKY_PX), "the new bar");

    // A refused list changes nothing.
    let mut nan = rest.clone();
    nan[1] = Mat4::from_cols_array(&[f32::NAN; 16]);
    let (before, mesh) = (kept, r.create_skinned_mesh(&skinned_bar(&s)).unwrap());
    assert!(
        r.set_skinned(vec![draw(mesh, rest), draw(mesh, nan)])
            .is_err()
    );
    let after = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(before.pixels == after.pixels && r.skinned_count() == 2);
}

/// T04-180: twenty enemies of a kind have one enemy's materials, and the kind that comes back finds them again, moved on
/// with the clock.
#[test]
fn draws_that_look_alike_share_their_materials() {
    use ss2_render_api::material_animation::{
        MaterialCurve, ShadeAnimation, ShadeTarget, ShadeTrack,
    };
    let _gpu = gpu_test_guard();
    let (Some(mut r), Some(mut fresh)) = (offscreen(), offscreen()) else {
        return;
    };
    let s = skeleton();
    let rest = s.model_transforms(&s.rest_pose()).unwrap();
    let turning = ShadeAnimation {
        tracks: vec![ShadeTrack {
            target: ShadeTarget::Colour,
            period: 2.0,
            curve: MaterialCurve::Gradient(vec![
                (0.0, 0xFF00_8000),
                (0.5, 0xFF00_0080),
                (1.0, 0xFF00_8000),
            ]),
        }],
        base: ([1.0, 1.0], [0.0, 0.0], 0.0),
    };
    let look = crate::ShadeLook {
        colour: [0.0, 0.0, 0.0, 1.0],
        full_bright: true,
        blend: ss2_render_api::particles::ParticleBlend::Opaque,
        base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
        shades: [None; 3],
        add: None,
        second_uv: [false; 4],
        third_uv: [false; 4],
        one_sided: false,
        layers: None,
        animation: Some(std::sync::Arc::new(turning)),
    };
    let bar_at = |mesh, x: f32| SkinnedDraw {
        transform: Mat4::from_translation(Vec3::new(x, 0.0, DEPTH)),
        tint: [1.0; 4],
        shade: Some(look.clone()),
        ..draw(mesh, rest.clone())
    };
    let red_at = |mesh, x: f32| SkinnedDraw {
        transform: Mat4::from_translation(Vec3::new(x, 0.0, DEPTH)),
        ..draw(mesh, rest.clone())
    };
    let picture = |r: &mut Renderer, time: f64| {
        r.set_animation_time(time);
        r.render_world_to_image(&Camera::default(), None, SKY)
            .unwrap()
    };

    let mesh = r.create_skinned_mesh(&skinned_bar(&s)).unwrap();
    let all = [bar_at(mesh, -0.7), red_at(mesh, 0.0), bar_at(mesh, 0.7)];
    r.set_skinned(Vec::new()).unwrap();
    r.set_skinned_after(0, &all).unwrap();
    assert_eq!((r.skinned_built(), r.skinned_looks_built()), (3, 2));
    for (time, colour) in [(0.0, 1), (1.0, 2)] {
        let shown = picture(&mut r, time);
        for x in [-0.7, 0.7] {
            let px = at(&shown, point(x, -0.6));
            assert!(
                px[colour] > 200 && px[3 - colour] < 20,
                "{x} at {time}: {px:?}"
            );
        }
    }

    // All of them go; time passes; some come again.
    r.set_skinned_after(0, &[]).unwrap();
    picture(&mut r, 1.2);
    r.set_skinned_after(0, &all[1..]).unwrap();
    assert_eq!((r.skinned_built(), r.skinned_looks_built()), (5, 2));
    let again = picture(&mut r, 1.6);
    let own = fresh.create_skinned_mesh(&skinned_bar(&s)).unwrap();
    fresh
        .set_skinned(vec![red_at(own, 0.0), bar_at(own, 0.7)])
        .unwrap();
    assert!(again.pixels == picture(&mut fresh, 1.6).pixels);

    // The next level's list lets go of what it does not draw.
    r.set_skinned(vec![red_at(mesh, 0.0)]).unwrap();
    r.set_skinned_after(1, &all).unwrap();
    assert_eq!(r.skinned_looks_built(), 3);
}

/// T03-104: the draws after the first few are given alone; the first ones stay where they were moved to, posed as they
/// were, and the picture is the one of the whole list given anew, the light of parts that stand together included.
#[test]
fn a_pool_whose_start_stays_draws_as_one_given_whole() {
    let _gpu = gpu_test_guard();
    let (Some(mut kept), Some(mut whole)) = (offscreen(), offscreen()) else {
        return;
    };
    let lamp = || SceneLight {
        colour: 0xC0_C0C0,
        ambient: 0x20_2020,
        dark: false,
        intensity: 1.0,
        rotation: Quat::IDENTITY,
        position: Vec3::new(-1.0, 2.0, 0.0),
        kind: SceneLightKind::Point {
            hot_spot: 0.5,
            fall_off: 9.0,
            cone: 7.0,
            soft: 7.0,
        },
    };
    let s = skeleton();
    let rest = s.model_transforms(&s.rest_pose()).unwrap();
    let mut pose = s.rest_pose();
    pose[1].rotation = Quat::from_rotation_z(FRAC_PI_2);
    let bent = s.model_transforms(&pose).unwrap();
    let placed = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, DEPTH));
    let bar_at = |mesh, x: f32, tint: [f32; 4]| SkinnedDraw {
        transform: placed(x),
        tint,
        ..draw(mesh, rest.clone())
    };
    let white = [1.0, 1.0, 1.0, 1.0];
    let mut meshes = Vec::new();
    for r in [&mut kept, &mut whole] {
        r.set_lights(Some(vec![lamp()])).unwrap();
        let small = r.create_skinned_mesh(&skinned_bar(&s)).unwrap();
        let mut long = skinned_bar(&s);
        for v in &mut long.vertices {
            v.position[1] *= 3.0;
        }
        let long = r.create_skinned_mesh(&long).unwrap();
        r.set_skinned(vec![bar_at(small, -0.7, white), bar_at(small, 0.0, RED)])
            .unwrap();
        meshes.push((small, long));
    }
    let picture = |r: &mut Renderer| {
        r.render_world_to_image(&Camera::default(), None, SKY)
            .unwrap()
            .pixels
    };
    // What comes and goes after the two: nothing, one, one that stands exactly where the first was given and is lit
    // with it, and nothing again.
    for (after, x) in [
        (None, 0.0),
        (Some(0.7), 0.1),
        (Some(-0.7), 0.2),
        (None, 0.3),
    ] {
        let after_them = |long| after.map(|x| bar_at(long, x, [0.0, 1.0, 0.0, 1.0]));
        let list: Vec<SkinnedDraw> = after_them(meshes[0].1).into_iter().collect();
        kept.set_skinned_after(2, &list).unwrap();
        let (small, long) = meshes[1];
        let mut list = vec![bar_at(small, -0.7, white), bar_at(small, 0.0, RED)];
        list.extend(after_them(long));
        whole.set_skinned(list).unwrap();
        // The second has been moved and bent since; the list given whole has to be told again.
        whole.set_bone_palette(1, &bent).unwrap();
        whole.set_skinned_transform(1, placed(x)).unwrap();
        if after.is_none() && x == 0.0 {
            kept.set_bone_palette(1, &bent).unwrap();
        }
        kept.set_skinned_transform(1, placed(x)).unwrap();
        assert_eq!(kept.skinned_count(), whole.skinned_count());
        assert!(picture(&mut kept) == picture(&mut whole), "{after:?}");
    }
    assert!(
        kept.set_skinned_after(3, &[]).is_err(),
        "only two are there"
    );
    assert_eq!(kept.skinned_count(), 2);
}

/// T09-281: a palette given with `set_bone_palette_shared` shows exactly what `set_bone_palette` shows, also for a
/// draw that was out of the view when it was given and is brought into it later, and an immediate palette given after
/// a shared one wins.
#[test]
fn a_shared_palette_is_written_when_its_draw_is_seen() {
    use std::sync::Arc;
    let _gpu = gpu_test_guard();
    let (Some(mut lazy), Some(mut plain)) = (offscreen(), offscreen()) else {
        return;
    };
    let s = skeleton();
    let rest = s.model_transforms(&s.rest_pose()).unwrap();
    let bent = s
        .model_transforms(
            &s.pose_from_tracks([], [(2, Quat::from_rotation_z(FRAC_PI_2).to_array())]),
        )
        .unwrap();
    let far = Mat4::from_translation(Vec3::new(40.0, 0.0, DEPTH));
    for r in [&mut lazy, &mut plain] {
        let mesh = r.create_skinned_mesh(&skinned_bar(&s)).unwrap();
        // The first is in view, the second is far off to the side, out of the frustum.
        r.set_skinned(vec![
            draw(mesh, rest.clone()),
            SkinnedDraw {
                transform: far,
                bounds: Aabb::new(Vec3::splat(-2.0), Vec3::splat(2.0)),
                ..draw(mesh, rest.clone())
            },
        ])
        .unwrap();
    }
    let shared: Arc<[Mat4]> = bent.clone().into();
    for i in 0..2 {
        lazy.set_bone_palette_shared(i, &shared).unwrap();
        plain.set_bone_palette(i, &bent).unwrap();
    }
    let camera = Camera::default();
    let same = |a: &mut Renderer, b: &mut Renderer, what: &str| {
        let (a, b) = (
            a.render_world_to_image(&camera, None, SKY).unwrap(),
            b.render_world_to_image(&camera, None, SKY).unwrap(),
        );
        assert!(a.pixels == b.pixels, "{what}");
        a
    };
    let img = same(&mut lazy, &mut plain, "bent, one out of view");
    assert_eq!(at(&img, point(0.0, 0.6)), SKY_PX, "the near bar is bent");
    // The far bar comes into the view: it must show the palette it was given while it was out of it.
    for r in [&mut lazy, &mut plain] {
        r.set_skinned_transform(1, Mat4::from_translation(Vec3::new(1.0, 0.0, DEPTH)))
            .unwrap();
    }
    let img = same(&mut lazy, &mut plain, "bent, both in view");
    assert!(
        close(at(&img, point(0.4, 0.1)), RED_PX),
        "the far bar is bent too"
    );
    // A palette given right after the shared one is the one shown.
    lazy.set_bone_palette_shared(0, &shared).unwrap();
    lazy.set_bone_palette(0, &rest).unwrap();
    plain.set_bone_palette(0, &rest).unwrap();
    same(&mut lazy, &mut plain, "upright again");
    // Refused as `set_bone_palette` refuses.
    let short: Arc<[Mat4]> = rest[..1].to_vec().into();
    assert!(lazy.set_bone_palette_shared(0, &short).is_err());
    let nan: Arc<[Mat4]> = vec![Mat4::from_cols_array(&[f32::NAN; 16]); rest.len()].into();
    assert!(lazy.set_bone_palette_shared(0, &nan).is_err());
    assert!(lazy.set_bone_palette_shared(7, &shared).is_err());
}

/// T04-011: the outline of a draw is white where the light sees it, in its own tile, posed as the draw is, and the
/// tile laid on a quad darkens it there only.
#[test]
fn an_outline_is_drawn_into_its_tile_and_darkens_what_it_is_laid_on() {
    use ss2_render_api::particles::{ParticleBatch, ParticleBlend, ParticleFrame, ParticleVertex};
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let s = skeleton();
    let mesh = r.create_skinned_mesh(&skinned_bar(&s)).unwrap();
    let palette = s.model_transforms(&s.rest_pose()).unwrap();
    // Behind the camera: only its shadow is seen.
    let mut hidden = draw(mesh, palette);
    hidden.transform = Mat4::from_translation(Vec3::new(0.0, 0.0, 50.0));
    r.set_skinned(vec![hidden]).unwrap();
    // The bar is 0.4 wide and 2 tall; the tile shows 2 by 4 metres of it.
    let view_projection = Mat4::from_cols(
        Vec3::new(1.0, 0.0, 0.0).extend(0.0),
        Vec3::new(0.0, 0.5, 0.0).extend(0.0),
        Vec3::ZERO.extend(0.0),
        Vec3::new(0.0, 0.0, 0.5).extend(1.0),
    );
    let outline = crate::Outline {
        instances: 0..1,
        view_projection,
    };
    // T03-104: asked for twice before a picture is drawn, the later ones are what it shows.
    let nothing = crate::Outline {
        instances: 0..0,
        ..outline.clone()
    };
    r.draw_outlines(64, &[nothing.clone(), nothing]).unwrap();
    let atlas = r
        .draw_outlines(64, &[outline.clone(), outline.clone()])
        .unwrap()
        .unwrap();
    let step = 1.0 / atlas.tiles as f32;
    // The second tile on a quad of 2 by 2 metres.
    let corner = |x: f32, y: f32| ParticleVertex {
        position: point(x, y).to_array(),
        uv: [step + (x * 0.5 + 0.5) * step, (0.5 - y * 0.5) * step],
        color: [128, 128, 128, 255],
    };
    let [a, b, c, d] =
        [(-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0), (1.0, 1.0)].map(|(x, y)| corner(x, y));
    r.set_particles(&ParticleFrame {
        vertices: vec![a, b, c, a, c, d],
        batches: vec![ParticleBatch {
            tiled: false,
            texture: Some(atlas.texture),
            blend: ParticleBlend::Darken,
            vertices: 0..6,
        }],
    })
    .unwrap();
    let img = r
        .render_world_to_image(&Camera::default(), None, SKY)
        .unwrap();
    assert!(
        close(at(&img, point(0.0, 0.0)), [0, 0, 0, 255]),
        "under the bar"
    );
    assert!(close(at(&img, point(0.6, 0.0)), SKY_PX), "beside it");
    assert!(close(at(&img, point(0.0, 0.8)), SKY_PX), "above it");
    let none = crate::Outline {
        instances: 0..2,
        ..outline
    };
    assert!(r.draw_outlines(64, &[none]).is_err(), "only one is drawn");
}

/// T04-159: the picture the outlines are drawn into is a small one (2 tiles in a row) for up to four shadows and the full one
/// (8 in a row) for more: at 512 pixels a tile the full one is 4,096 pixels a side, cleared and stored for a single shadow.
#[test]
fn the_outline_picture_has_no_more_tiles_than_the_shadows_need() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen() else {
        return;
    };
    let s = skeleton();
    let mesh = r.create_skinned_mesh(&skinned_bar(&s)).unwrap();
    let palette = s.model_transforms(&s.rest_pose()).unwrap();
    r.set_skinned(vec![draw(mesh, palette)]).unwrap();
    let outline = crate::Outline {
        instances: 0..1,
        view_projection: Mat4::IDENTITY,
    };
    let tiles = |r: &mut Renderer, count: usize| {
        let wanted = vec![outline.clone(); count];
        let atlas = r.draw_outlines(64, &wanted).unwrap().unwrap();
        // Every outline has a tile, and the texture is the same again for the same count.
        assert!(atlas.tiles * atlas.tiles >= count as u32, "{count}");
        atlas
    };
    let counts = [1, 2, 3, 4, 5, 16, 17, 64];
    let got: Vec<u32> = counts.iter().map(|&c| tiles(&mut r, c).tiles).collect();
    assert_eq!(got, [2, 2, 2, 2, 8, 8, 8, 8]);
    let (a, b) = (tiles(&mut r, 1), tiles(&mut r, 1));
    assert_eq!(a, b, "a size once made is used again");
    assert_eq!(tiles(&mut r, 64), tiles(&mut r, 64), "so is the full one");
}
