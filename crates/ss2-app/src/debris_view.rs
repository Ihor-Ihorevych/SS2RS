//! Drawing the pieces of broken models (T09-160): [`ss2_game::debris`] fed with the breaks of the
//! frame and drawn as extra static batches with the projectiles' bodies. The tools that fly off
//! the characters (T09-215: the neanderthal's shield, a body's club) are such pieces too.

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Vec3};
use ss2_format_mdl::DestructionDebris;
use ss2_game::combat_fx::CombatFx;
use ss2_game::debris::{Debris, PieceBody, destruction_of, piece_body};
use ss2_physics::controller::FluidColumn;
use ss2_physics::query::SpatialQuery;
use ss2_render::{Renderer, WorldBatch};
use ss2_vfs::Vfs;

use crate::item_render::ItemModelCache;

/// The pieces of the level being played and what they are drawn with.
#[derive(Default)]
pub(crate) struct DebrisView {
    debris: Debris,
    /// The debris effects of the models that broke, by path.
    effects: BTreeMap<String, Vec<DestructionDebris>>,
    /// What each piece model weighs against water (T07-064), by lower-case path.
    bodies: BTreeMap<String, PieceBody>,
    models: ItemModelCache,
    /// The renderer world the models were uploaded into.
    uploaded_for: Option<u64>,
}

impl DebrisView {
    /// Throw the pieces of every model that broke among `events`, and the tools that flew off
    /// the characters (T09-215).
    pub(crate) fn take(&mut self, events: &[CombatFx], vfs: &dyn Vfs) {
        for event in events {
            if let CombatFx::ToolFlew(tool) = event {
                self.debris.fling(
                    &tool.model,
                    tool.position,
                    tool.rotation,
                    tool.stretch,
                    tool.velocity,
                    tool.spin,
                    tool.life,
                );
                continue;
            }
            let CombatFx::Broke(at) = event else {
                continue;
            };
            let effects = self
                .effects
                .entry(at.model.to_ascii_lowercase())
                .or_insert_with(|| {
                    destruction_of(vfs, &at.model).map_or_else(Vec::new, |c| c.debris)
                });
            // What the pieces of this model weigh, read once (a model with no mechanism: unknown).
            for model in effects
                .iter()
                .flat_map(|e| e.alternatives.iter().map(|a| a.model.to_ascii_lowercase()))
            {
                self.bodies
                    .entry(model.clone())
                    .or_insert_with(|| piece_body(vfs, &model).unwrap_or_default());
            }
            let bodies = &self.bodies;
            let body = |model: &str| {
                bodies
                    .get(&model.to_ascii_lowercase())
                    .copied()
                    .unwrap_or_default()
            };
            for effect in effects.iter() {
                self.debris.spawn_weighing(effect, at, &body);
            }
        }
    }

    /// Move the pieces `dt` seconds on `world` (`water(feet, height)`: the fluid a body is in, T07-064) and give the
    /// batches that draw them.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        world: &dyn SpatialQuery,
        water: &dyn Fn(Vec3, f32) -> Option<FluidColumn>,
        gravity: Vec3,
        dt: f32,
    ) -> Vec<WorldBatch> {
        self.debris.step_in_water(world, gravity, dt, water);
        let generation = renderer.world_generation();
        if self.uploaded_for != Some(generation) {
            self.models = ItemModelCache::new();
            self.uploaded_for = Some(generation);
        }
        let mut placed: BTreeMap<&str, Vec<Mat4>> = BTreeMap::new();
        for piece in self.debris.pieces() {
            placed.entry(piece.model.as_str()).or_default().push(
                Mat4::from_scale_rotation_translation(
                    Vec3::splat(piece.stretch),
                    piece.rotation,
                    piece.position,
                ),
            );
        }
        let mut batches = Vec::new();
        for (model, instances) in placed {
            self.models
                .push(renderer, vfs, model, &instances, &mut batches);
        }
        batches
    }
}
