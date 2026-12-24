//! The one `unsafe` call of the renderer: making a `wgpu::PipelineCache` from bytes that came from disk (T05-008).
//!
//! `unsafe_code` is denied for the workspace; this module alone allows it (see `docs/CODING_STANDARDS.md`, "Unsafe"),
//! and has no other `unsafe` in it. It is small on purpose: everything that decides whether the bytes may be used is in
//! [`crate::pipeline_cache`], and the function here takes only what that module's `decode` hands out.

#![allow(unsafe_code)]

use crate::pipeline_cache::Checked;

/// Make the pipeline cache of `device`, starting from `data` if there is any.
///
/// The caller has seen that `device` was made with `Features::PIPELINE_CACHE` (the feature is asked for only where the
/// adapter offers it), which is what wgpu needs to return a cache and not an error.
pub(crate) fn create(device: &wgpu::Device, data: Option<Checked<'_>>) -> wgpu::PipelineCache {
    // SAFETY: wgpu requires that `data`, when it is set, "must have previously been returned from a call to
    // `PipelineCache::get_data`", and says it is used only if it came from an adapter with the same
    // `util::pipeline_cache_key`. `Checked` is made by `pipeline_cache::decode` alone, and `decode` lets bytes through
    // only when the file has our magic and format version, names this adapter's `pipeline_cache_key` and this driver
    // string, and holds a payload of exactly the length and checksum recorded when it was written. The only writer of
    // such a file stores nothing but the bytes `PipelineCache::get_data` returned (`PipelineStore::save`). So the
    // bytes are an unmodified `get_data` result of this adapter class and driver, except if somebody edits the file
    // and its checksum on purpose, which wgpu itself says it does not protect against (the cache folder is the
    // player's own, like the settings). With no data nothing is read at all. `fallback: true` makes wgpu start an
    // empty cache when its own header checks refuse the bytes (for example after a driver update), and the call
    // stays inside the renderer's error scopes, so a refusal is logged and not a panic.
    unsafe {
        device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
            label: Some("ss2 pipeline cache"),
            data: data.map(Checked::bytes),
            fallback: true,
        })
    }
}
