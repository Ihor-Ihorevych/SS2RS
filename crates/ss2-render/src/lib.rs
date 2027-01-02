//! ss2-render — wgpu renderer (track T04): the 2D/UI renderer (quads, text, images, 9-slice, scissor,
//! render-to-texture; `docs/UI_RENDERER.md`).

mod astc;
#[cfg(test)]
mod astc_gpu_tests;
mod batch;
mod bc;
mod blend_order;
mod bloom;
mod context;
mod debug_lines;
#[cfg(test)]
mod debug_lines_gpu_tests;
mod drawing;
#[cfg(test)]
mod far_side_gpu_tests;
mod flares;
#[cfg(test)]
mod flares_gpu_tests;
mod fxaa;
#[cfg(test)]
mod fxaa_gpu_tests;
mod gamma;
#[cfg(test)]
mod gamma_gpu_tests;
pub mod golden;
pub mod gpu;
mod gpu_errors;
#[cfg(test)]
mod gpu_errors_gpu_tests;
mod gpu_timer;
#[cfg(test)]
mod gpu_timer_gpu_tests;
mod guarded;
#[cfg(test)]
mod guarded_gpu_tests;
mod hud_frame;
mod image_diff;
mod images;
pub mod made;
mod memory_notes;
mod mips;
#[cfg(test)]
mod model_cull_gpu_tests;
#[cfg(test)]
mod model_lod_gpu_tests;
mod nine_slice;
#[cfg(test)]
mod no_room_gpu_tests;
pub mod particles;
#[cfg(test)]
mod particles_gpu_tests;
mod pipeline_cache;
#[cfg(test)]
mod pipeline_cache_gpu_tests;
mod pipeline_cache_open;
#[cfg(test)]
mod plain_gpu_tests;
mod plan;
mod quality_test;
mod scissor;
#[cfg(test)]
mod shader_reload_gpu_tests;
mod shader_source;
#[cfg(test)]
mod shader_validation_tests;
#[cfg(test)]
mod skinned_gpu_tests;
mod text;
mod trim;
mod ui_frame;
#[cfg(test)]
mod ui_gpu_tests;
mod video_memory;
mod viewmodel;
#[cfg(test)]
mod viewmodel_gpu_tests;
mod world;
#[cfg(test)]
mod world_gpu_tests;

pub use batch::*;
pub use bc::{NO_BC_ENV, TextureMemory};
pub use bloom::DEFAULT_BLOOM_BIAS;
pub use context::*;
pub use debug_lines::push_debug_labels;
pub use gamma::GammaRamp;
pub use guarded::{Full as SmallCard, pretend_over as pretend_small_card};
pub use hud_frame::push_hud_frame;
pub use image_diff::*;
pub use nine_slice::*;
pub use quality_test::tier_for_fill_rate;
pub use scissor::*;
pub use shader_source::{SHADER_DIR, SHADER_FILES};
pub use text::text_width;
pub use ui_frame::{Filter, ImageDraw, ImageHandle, NineSliceDraw, UiCommand, UiFrame};
pub use video_memory::{
    PRETEND_ENV as VIDEO_MEMORY_ENV, highest_tier_for, targets_estimate, texture_room,
};
pub use viewmodel::{ViewModel, widen_fov_x};
pub use world::crumbs::{CrumbField, CrumbInstance, CrumbLighting, CrumbPart, CrumbRun, CrumbTile};
pub use world::layered::{LayerTexture, LayeredBatch};
pub use world::outlines::{Outline, OutlineAtlas};
pub use world::passes::{PassLook, PassLookProgram};
pub use world::refraction::{RefractionBatch, RefractionLook};
pub use world::water::WaterBatch;
pub use world::{
    MeshHandle, ShadeLook, SkinnedDraw, SkinnedMeshHandle, SkyBatch, TextureHandle, WorldBatch,
};
