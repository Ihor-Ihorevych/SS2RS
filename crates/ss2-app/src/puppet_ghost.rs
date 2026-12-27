//! Puppet models drawn without a puppet (T11-019): the demo viewer draws the original's recorded enemies, which
//! exist only as a track in a demo, with the same models, textures and clips [`super::rebuild`] gives the level's
//! own puppets.
//!
//! A child of [`super`] so it can use its private model cache and draw builder. One [`GhostSlot`] holds the
//! renderer draws of one entity: they are added once ([`add_ghost`], hidden), then every frame the viewer either
//! places the slot ([`place_ghost`]: a transform and a pose) or hides it ([`hide_ghost`]), so the whole set is
//! uploaded once and a scrub is just matrices and palettes.

use super::*;

/// Where a hidden draw sits: far below any level, outside every view.
fn hidden_transform() -> Mat4 {
    Mat4::from_translation(Vec3::new(0.0, -100_000.0, 0.0))
}

/// One entity's draws in the renderer's skinned pool.
pub(crate) struct GhostSlot {
    first: usize,
    parts: usize,
    ep_path: String,
    shown: bool,
}

/// Add the model of puppet parameter file `ep_path` to `draws` (hidden), its colours multiplied by `tint`.
/// `None` when the file names no model this build can load: the caller draws a box instead.
pub(crate) fn add_ghost(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    cache: &mut PuppetModelCache,
    ep_path: &str,
    draws: &mut PoolDraws,
    tint: [f32; 4],
) -> Option<GhostSlot> {
    let model = cache.get_or_load(renderer, vfs, ep_path)?;
    let from = draws.draws.len();
    let (first, parts) = draws.push_model(model, hidden_transform());
    for draw in &mut draws.draws[from..] {
        for (channel, by) in draw.tint.iter_mut().zip(tint) {
            *channel *= by;
        }
    }
    Some(GhostSlot {
        first,
        parts,
        ep_path: ep_path.to_string(),
        shown: false,
    })
}

/// Show the slot at `transform`, posed by `intent`'s clip `time` seconds into it (a looping clip wraps, a death
/// clip holds its last frame).
///
/// # Errors
/// When the renderer refuses a matrix or a palette (the slot's draws are not in its pool any more).
pub(crate) fn place_ghost(
    renderer: &mut Renderer,
    cache: &PuppetModelCache,
    slot: &mut GhostSlot,
    transform: Mat4,
    intent: AnimIntent,
    time: f32,
) -> Result<(), String> {
    let Some(Some(model)) = cache.models.get(&slot.ep_path) else {
        return Ok(());
    };
    let player = start_player(&model.skinned, intent, None, 0.0);
    let palette: Arc<[Mat4]> = model.skinned.palette_of(&player, time).into();
    for i in 0..slot.parts {
        renderer
            .set_skinned_transform(slot.first + i, transform)
            .map_err(|e| e.to_string())?;
        renderer
            .set_bone_palette_shared(slot.first + i, &palette)
            .map_err(|e| e.to_string())?;
    }
    slot.shown = true;
    Ok(())
}

/// Take the slot out of the picture (nothing is sent when it already is).
///
/// # Errors
/// When the renderer refuses the matrix.
pub(crate) fn hide_ghost(renderer: &mut Renderer, slot: &mut GhostSlot) -> Result<(), String> {
    if slot.shown {
        for i in 0..slot.parts {
            renderer
                .set_skinned_transform(slot.first + i, hidden_transform())
                .map_err(|e| e.to_string())?;
        }
        slot.shown = false;
    }
    Ok(())
}
