//! A card with little memory (T04-157): the texture detail option sends fewer levels to the card, a texture that does not fit
//! is sent smaller and not grey, and what the card refuses (a mesh, a render target, a buffer in play) does not end the game.
//! The card is not filled: the objects over a size are refused as out of memory in our own code (`guarded::pretend_over`).
//! They need a GPU adapter (a software one is fine) and skip with a message when there is none.

use ss2_core::math::{Mat4, Vec3};
use ss2_render_api::Camera;
use ss2_render_api::scene_data::{MeshData, MeshVertex, TexelFormat, TextureData};
use ss2_render_api::texture_sampling::WorldSampling;
use ss2_ui::Color;

use crate::gpu::gpu_test_guard;
use crate::{ImageRgba8, RenderError, Renderer, WorldBatch};

const SKY: Color = Color([0.2, 0.4, 0.6, 1.0]);
const SKY_PX: [u8; 4] = [51, 102, 153, 255];

fn offscreen(size: (u32, u32)) -> Option<Renderer> {
    match Renderer::new_offscreen(size) {
        Ok(r) => Some(r),
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            None
        }
        Err(e) => panic!("renderer creation failed: {e}"),
    }
}

fn px(img: &ImageRgba8, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * img.width + x) * 4) as usize;
    img.pixels[i..i + 4].try_into().unwrap()
}

fn square() -> MeshData {
    let v = |x: f32, y: f32| MeshVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [(x + 1.0) / 2.0, (1.0 - y) / 2.0],
    };
    MeshData {
        vertices: vec![v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)],
        indices: vec![0, 1, 2, 0, 2, 3],
        lightmap_uvs: None,
        tangents: None,
    }
}

fn red_batch(mesh: crate::MeshHandle, texture: Option<crate::TextureHandle>) -> WorldBatch {
    WorldBatch {
        mesh,
        texture,
        tint: [1.0, 0.0, 0.0, 1.0],
        alpha_cutoff: None,
        instances: vec![Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0))],
        lightmap: None,
        shade: None,
        passes: Vec::new(),
    }
}

/// A texture of `size` squared white texels with a whole chain, each level a plain white one.
fn white_chain(size: u32) -> TextureData {
    let mut mips = Vec::new();
    let mut side = size;
    loop {
        mips.push(vec![255; (side * side * 4) as usize]);
        if side == 1 {
            break;
        }
        side /= 2;
    }
    TextureData {
        width: size,
        height: size,
        format: TexelFormat::Rgba8,
        mips,
        repeat_u: true,
        repeat_v: true,
        ..TextureData::solid([255; 4])
    }
}

fn level_bytes(levels: std::ops::RangeFrom<usize>, size: u32) -> u64 {
    let chain = white_chain(size);
    chain.mips[levels].iter().map(|l| l.len() as u64).sum()
}

fn shot(r: &mut Renderer) -> ImageRgba8 {
    r.render_world_to_image(&Camera::default(), None, SKY)
        .unwrap()
}

#[test]
fn the_texture_detail_option_does_not_send_the_top_levels_to_the_card() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((32, 32)) else {
        return;
    };
    for (skipped, sent_from) in [(0u8, 0usize), (1, 1), (2, 2)] {
        r.set_world_sampling(WorldSampling {
            anisotropy: 1,
            skipped_mips: skipped,
        });
        r.clear_world();
        r.create_texture(&white_chain(64)).unwrap();
        let memory = r.texture_memory();
        assert_eq!(
            memory.bytes,
            level_bytes(sent_from.., 64),
            "skipping {skipped} levels: the card is sent the rest"
        );
        assert_eq!(memory.left_out_levels, u32::from(skipped));
        assert_eq!(memory.shrunk, 0, "that is what the option asks for");
    }
}

/// The glows, lens flares, particles and reflection cube maps were never cut by the option (it was a clamp in the world's sampler,
/// which they do not read through): a texture made for them keeps its levels at any texture size.
#[test]
fn a_texture_of_a_glow_or_a_particle_keeps_its_levels_at_any_texture_size() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((32, 32)) else {
        return;
    };
    r.set_world_sampling(WorldSampling {
        anisotropy: 1,
        skipped_mips: 2,
    });
    r.clear_world();
    r.create_texture_whole(&white_chain(64)).unwrap();
    let memory = r.texture_memory();
    assert_eq!(memory.bytes, level_bytes(0.., 64), "all of it is sent");
    assert_eq!(memory.left_out_levels, 0);
    // The same picture asked for as a wall's texture is the cut one: the two are not taken for each other.
    r.create_texture(&white_chain(64)).unwrap();
    let memory = r.texture_memory();
    assert_eq!(memory.left_out_levels, 2);
    assert_eq!(
        memory.bytes,
        level_bytes(0.., 64) + level_bytes(2.., 64),
        "both are on the card"
    );
}

/// A cube map is read only through the cube sampler, which never skipped levels: it keeps them at any texture size.
#[test]
fn a_cube_map_keeps_its_levels_at_any_texture_size() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((32, 32)) else {
        return;
    };
    r.set_world_sampling(WorldSampling {
        anisotropy: 1,
        skipped_mips: 2,
    });
    r.clear_world();
    let mut cube = white_chain(16);
    cube.cube = true;
    for level in &mut cube.mips {
        *level = level.repeat(6);
    }
    r.create_texture(&cube).unwrap();
    let memory = r.texture_memory();
    assert_eq!(memory.left_out_levels, 0, "none is left out of a cube map");
    assert_eq!(memory.bytes, 6 * level_bytes(0.., 16));
}

/// What is seen of a texture whose top levels are left out is what the same lower levels look like as a texture of their own
/// (what the sampler's clamp showed before the levels were not sent).
#[test]
fn a_texture_without_its_top_levels_looks_as_the_lower_levels_alone_do() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    // Level 0 is black and level 2 white: the picture of the third level shows white only if the first two are not read.
    let mut black_top = white_chain(64);
    black_top.mips[0] = vec![0; black_top.mips[0].len()];
    black_top.mips[1] = vec![0; black_top.mips[1].len()];
    for level in &mut black_top.mips {
        for texel in level.as_chunks_mut::<4>().0 {
            texel[3] = 255;
        }
    }
    let mut picture = |skipped: u8, texture: &TextureData| {
        r.set_world_sampling(WorldSampling {
            anisotropy: 1,
            skipped_mips: skipped,
        });
        r.clear_world();
        let mesh = r.create_mesh(&square()).unwrap();
        let texture = r.create_texture(texture).unwrap();
        let mut b = red_batch(mesh, Some(texture));
        b.tint = [1.0; 4];
        r.set_world(vec![b]).unwrap();
        shot(&mut r)
    };
    let full = picture(0, &black_top);
    let skipped = picture(2, &black_top);
    let mut alone = black_top.clone();
    alone.mips.drain(..2);
    alone.width = 16;
    alone.height = 16;
    let lower_alone = picture(0, &alone);
    // At 64 pixels the 2 m square at 3 m shows about 20 texels across: level 0 is read (black) without the option.
    assert!(px(&full, 32, 32)[0] < 60, "{:?}", px(&full, 32, 32));
    assert!(px(&skipped, 32, 32)[0] > 200, "{:?}", px(&skipped, 32, 32));
    assert_eq!(skipped.pixels, lower_alone.pixels);
}

/// A block-compressed texture whose next levels are not a multiple of four across cannot start there: it keeps them and the view
/// starts above them, which is what the clamp did for all of them.
#[test]
fn a_block_texture_that_cannot_be_cut_is_still_drawn_from_the_level_asked_for() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    // 12 x 12 BC1: levels of 12, 6, 3 and 1; every block is solid red, but the last two levels are solid green.
    let block = |c0: u16| {
        let mut b = c0.to_le_bytes().to_vec();
        b.extend([0; 6]);
        b
    };
    let red = 0xF800u16;
    let green = 0x07E0u16;
    let level = |blocks: usize, c: u16| (0..blocks).flat_map(|_| block(c)).collect::<Vec<u8>>();
    let texture = TextureData {
        width: 12,
        height: 12,
        format: TexelFormat::Bc1,
        mips: vec![
            level(9, red),
            level(4, red),
            level(1, green),
            level(1, green),
        ],
        repeat_u: false,
        repeat_v: false,
        ..TextureData::solid([255; 4])
    };
    r.set_world_sampling(WorldSampling {
        anisotropy: 1,
        skipped_mips: 2,
    });
    let before = r.gpu_problems();
    let mesh = r.create_mesh(&square()).unwrap();
    let handle = r.create_texture(&texture).unwrap();
    let mut b = red_batch(mesh, Some(handle));
    b.tint = [1.0; 4];
    r.set_world(vec![b]).unwrap();
    let img = shot(&mut r);
    assert_eq!(r.gpu_problems(), before, "the card took it");
    let middle = px(&img, 32, 32);
    assert!(
        middle[1] > 150 && middle[0] < 100,
        "level 2 (green) is read: {middle:?}"
    );
}

#[test]
fn a_texture_that_would_pass_the_room_of_the_level_is_sent_smaller() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((32, 32)) else {
        return;
    };
    r.set_world_sampling(WorldSampling {
        anisotropy: 1,
        skipped_mips: 0,
    });
    r.clear_world();
    // Room for the first texture from its second level on and for nothing more.
    r.set_texture_room(Some(level_bytes(1.., 64)));
    r.create_texture(&white_chain(64)).unwrap();
    let memory = r.texture_memory();
    assert_eq!(memory.bytes, level_bytes(1.., 64));
    assert_eq!((memory.left_out_levels, memory.shrunk), (1, 1));
    // A second one has no room at all: its smallest level is what it gets.
    let mut other = white_chain(32);
    other.mips[0][0] = 7;
    r.create_texture(&other).unwrap();
    let memory = r.texture_memory();
    assert_eq!(memory.shrunk, 2);
    assert_eq!(memory.bytes, level_bytes(1.., 64) + 4);
    // The room is kept when the world is dropped, and a level that fits is whole.
    r.clear_world();
    r.set_texture_room(None);
    r.create_texture(&white_chain(64)).unwrap();
    assert_eq!(r.texture_memory().bytes, level_bytes(0.., 64));
}

#[test]
fn a_texture_the_card_refuses_is_tried_smaller_before_it_is_grey() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    r.set_world_sampling(WorldSampling {
        anisotropy: 1,
        skipped_mips: 0,
    });
    let mesh = r.create_mesh(&square()).unwrap();
    // 64 squared takes 21 840 bytes with its levels and 5 456 from its second one on.
    let full = crate::guarded::pretend_over(10_000);
    let failures = crate::guarded::failures();
    let handle = r.create_texture(&white_chain(64)).unwrap();
    drop(full);
    assert_eq!(
        crate::guarded::failures(),
        failures + 1,
        "the whole texture was refused once"
    );
    let memory = r.texture_memory();
    assert_eq!((memory.left_out_levels, memory.shrunk), (1, 1));
    assert_eq!(memory.bytes, level_bytes(1.., 64));
    let mut b = red_batch(mesh, Some(handle));
    b.tint = [1.0; 4];
    r.set_world(vec![b]).unwrap();
    let img = shot(&mut r);
    // White (the texture), not the mid-grey of a texture the card gave up on.
    assert!(px(&img, 32, 32)[0] > 200, "{:?}", px(&img, 32, 32));
}

#[test]
fn a_mesh_the_card_has_no_room_for_is_an_error_the_game_can_answer_and_leaves_nothing_behind() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    {
        let _full = crate::guarded::pretend_over(60);
        let error = r.create_mesh(&square()).unwrap_err();
        assert!(matches!(error, RenderError::OutOfMemory(_)), "{error}");
        assert!(error.to_string().starts_with(crate::NO_ROOM), "{error}");
    }
    // The card has room again: the same mesh is made and drawn, and the failed one left no handle that is not.
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![red_batch(mesh, None)]).unwrap();
    assert_eq!(px(&shot(&mut r), 32, 32)[0], 255);
}

#[test]
fn a_render_target_that_does_not_fit_after_a_resize_costs_samples_and_not_the_game() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    if r.set_msaa(4) < 4 {
        eprintln!("SKIPPED (no 4x multisampling)");
        return;
    }
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![red_batch(mesh, None)]).unwrap();
    assert_eq!(px(&shot(&mut r), 32, 32)[0], 255, "it draws while it fits");
    // The window grows (here: the card's room shrinks): the depth of 72 x 72 takes 82 944 bytes at 4 samples, 41 472 at 2.
    let _full = crate::guarded::pretend_over(50_000);
    r.resize(72, 72);
    let generation = r.world_generation();
    let picture = shot(&mut r);
    assert_eq!(
        px(&picture, 36, 36),
        SKY_PX,
        "the picture of the frame that did not fit is the clear colour"
    );
    assert_eq!(r.msaa(), 2, "four samples went to two");
    assert_ne!(
        r.world_generation(),
        generation,
        "the owner sends the level again"
    );
    let notes = r.take_memory_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("short of memory") && notes[0].contains("2x"),
        "{notes:?}"
    );
    assert!(r.take_memory_notes().is_empty(), "each is told once");
    // The owner asks for four again when it sends the level again: the card's answer stays two.
    assert_eq!(r.set_msaa(4), 2);
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![red_batch(mesh, None)]).unwrap();
    assert_eq!(px(&shot(&mut r), 36, 36)[0], 255);
}

#[test]
fn a_scaled_target_the_card_refuses_means_the_world_is_drawn_straight() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![red_batch(mesh, None)]).unwrap();
    r.set_render_scale(0.5);
    let _refused = crate::guarded::refuse("render-scale target");
    let picture = shot(&mut r);
    assert_eq!(r.scaled_target_size_for_tests(), None, "no target was made");
    assert_eq!(px(&picture, 32, 32)[0], 255, "the world is there");
    assert_eq!(px(&picture, 0, 0), SKY_PX);
}

#[test]
fn particles_the_card_has_no_room_for_are_not_drawn_and_the_frame_goes_on() {
    use ss2_render_api::particles::{ParticleBlend, ParticleFrame};
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    let mut frame = ParticleFrame::default();
    frame.push_quad(
        None,
        ParticleBlend::Alpha,
        [
            [-1.0, 1.0, -2.0],
            [-1.0, -1.0, -2.0],
            [1.0, -1.0, -2.0],
            [1.0, 1.0, -2.0],
        ],
        [0.0, 0.0, 1.0, 1.0],
        [0, 255, 0, 255],
    );
    {
        let _full = crate::guarded::pretend_over(1000);
        r.set_particles(&frame).unwrap();
        let picture = shot(&mut r);
        assert_eq!(
            px(&picture, 32, 32),
            SKY_PX,
            "nothing is drawn, and the frame is"
        );
    }
    r.set_particles(&frame).unwrap();
    assert!(
        px(&shot(&mut r), 32, 32)[1] > 150,
        "the next frame has them"
    );
}

#[test]
fn a_card_that_cannot_hold_the_targets_of_the_window_with_four_samples_starts_with_fewer() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    if r.set_msaa(4) < 4 {
        eprintln!("SKIPPED (no 4x multisampling)");
        return;
    }
    // A card whose memory is not known is left as it is.
    r.pretend_video_memory(None);
    assert_eq!(r.fit_textures_to_card(), None);
    assert_eq!(r.msaa(), 4);
    // The targets of this window with four samples take 17 MiB (the outlines' 16 and the rest); 40 MiB of card holds them in half.
    r.pretend_video_memory(Some(40 << 20));
    let room = r.fit_textures_to_card().expect("a room");
    assert_eq!(r.msaa(), 4);
    assert!(room >= 32 << 20, "{room}");
    assert!(r.take_memory_notes().is_empty());
    // 24 MiB of card holds the targets of this window only without the multisampling.
    r.pretend_video_memory(Some(24 << 20));
    r.fit_textures_to_card().expect("a room");
    assert_eq!(r.msaa(), 1, "the samples went down with the card");
    assert_eq!(
        r.set_msaa(4),
        1,
        "and an owner that asks for four again is told the answer"
    );
    let notes = r.take_memory_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("24 MiB") && notes[0].contains("1x"),
        "{notes:?}"
    );
    // The window changes: what the card could not hold is asked for again.
    r.resize(32, 32);
    assert_eq!(r.set_msaa(4), 4);
}

#[test]
fn leaving_a_level_gives_back_the_targets_of_its_picture() {
    let _gpu = gpu_test_guard();
    let Some(mut r) = offscreen((64, 64)) else {
        return;
    };
    if r.set_msaa(4) < 4 {
        eprintln!("SKIPPED (no 4x multisampling)");
        return;
    }
    let held = |r: &Renderer, label: &str| -> u64 {
        r.gpu_memory().map_or(0, |m| {
            m.by_label
                .iter()
                .filter(|(l, _, _)| l == label)
                .map(|(_, _, bytes)| *bytes)
                .sum()
        })
    };
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![red_batch(mesh, None)]).unwrap();
    assert_eq!(px(&shot(&mut r), 32, 32)[0], 255);
    assert!(held(&r, "world depth") > 0 && held(&r, "world multisampled colour") > 0);
    // The menu draws no world: it does not hold what the world was drawn into (100 MiB at 1920 x 1080 with four samples).
    r.clear_world();
    assert_eq!(held(&r, "world depth"), 0);
    assert_eq!(held(&r, "world multisampled colour"), 0);
    // The next level makes them again.
    let mesh = r.create_mesh(&square()).unwrap();
    r.set_world(vec![red_batch(mesh, None)]).unwrap();
    assert_eq!(px(&shot(&mut r), 32, 32)[0], 255);
    assert!(held(&r, "world depth") > 0);
}
