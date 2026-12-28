//! Drawing the pieces of broken models (T09-160): [`ss2_game::debris`] fed with the breaks of the
//! frame and drawn as extra static batches with the projectiles' bodies. The tools that fly off
//! the characters (T09-215: the neanderthal's shield, a body's club) are such pieces too, and the
//! body parts and flesh of a puppet that burst apart as it died.

use std::collections::{BTreeMap, BTreeSet};

use ss2_core::math::{Mat4, Vec3};
use ss2_format_mdl::{DestructionConfig, DestructionDebris, DestructionShaker};
use ss2_game::combat_fx::{CombatFx, DeathBurst};
use ss2_game::debris::{
    BlastPush, Debris, ModelBreak, Piece, PieceBody, destruction_of, piece_body,
};
use ss2_game::fluids::Soak;
use ss2_game::model_clips::puppet_model_path;
use ss2_game::shaker::ShakingParams;
use ss2_physics::query::SpatialQuery;
use ss2_render::Renderer;
use ss2_vfs::Vfs;

use crate::item_render::ItemModelCache;
use crate::projectile_render::Bodies;

/// Where the named bones of a puppet that burst were: bone-to-model matrices by lower-case name.
pub(crate) type BonePoses<'a> = dyn Fn(&DeathBurst, &[String]) -> Vec<(String, Mat4)> + 'a;
/// How fast a puppet that burst apart was moving.
pub(crate) type DeathSpeeds<'a> = dyn Fn(&DeathBurst) -> Vec3 + 'a;

/// Where an exploding body's blast acts above its feet, metres (T09-303).
const BLAST_LIFT: f32 = 0.2;

/// What a model throws and shakes as it breaks.
#[derive(Default)]
struct Breaking {
    debris: Vec<DestructionDebris>,
    shakers: Vec<DestructionShaker>,
}

impl From<DestructionConfig> for Breaking {
    fn from(config: DestructionConfig) -> Self {
        Self {
            debris: config.debris,
            shakers: config.shakers,
        }
    }
}

/// The pieces of the level being played and what they are drawn with.
#[derive(Default)]
pub(crate) struct DebrisView {
    debris: Debris,
    /// What the models that can break do then, by lower-case path.
    breaking: BTreeMap<String, Breaking>,
    /// What each piece model weighs against water (T07-064), by lower-case path.
    bodies: BTreeMap<String, PieceBody>,
    /// The model of each kind of puppet, by parameter file.
    puppets: BTreeMap<String, Option<String>>,
    models: ItemModelCache,
    /// The renderer world the models were uploaded into.
    uploaded_for: Option<u64>,
}

impl DebrisView {
    /// What was read of the pieces, for another game in the same level (T02-049) or the chapter begun again: none has
    /// flown yet.
    pub(crate) fn begun_anew(self) -> Self {
        let Self {
            debris: _,
            breaking,
            bodies,
            puppets,
            models,
            uploaded_for,
        } = self;
        Self {
            debris: Debris::default(),
            breaking,
            bodies,
            puppets,
            models: models.begun_anew(),
            uploaded_for,
        }
    }

    /// Keep what the model at `model` does as it breaks (`config`: its destruction configuration, `None` for a model
    /// without one). Returns the models of its pieces, for [`Self::load_piece`].
    pub(crate) fn prepare_break(
        &mut self,
        model: &str,
        config: Option<DestructionConfig>,
    ) -> BTreeSet<String> {
        let breaking = config.map(Breaking::from).unwrap_or_default();
        let pieces = (breaking.debris.iter())
            .flat_map(|effect| effect.alternatives.iter().map(|a| a.model.clone()))
            .collect();
        self.breaking.insert(model.to_ascii_lowercase(), breaking);
        pieces
    }

    /// Read and upload the piece `model` now, not in the frame it first flies.
    pub(crate) fn load_piece(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs, model: &str) {
        self.keep_up(renderer);
        self.bodies
            .entry(model.to_ascii_lowercase())
            .or_insert_with(|| {
                crate::load_ahead::memo("piece body", &crate::load_ahead::key_of(model), || {
                    piece_body(vfs, model)
                })
                .unwrap_or_default()
            });
        self.models.load(renderer, vfs, model);
    }

    /// Forget the uploads of a renderer world that is gone.
    fn keep_up(&mut self, renderer: &Renderer) {
        let generation = renderer.world_generation();
        if self.uploaded_for != Some(generation) {
            self.models = ItemModelCache::new();
            self.uploaded_for = Some(generation);
        }
    }

    /// What the model at `path` does as it breaks, read once.
    fn breaking_of(&mut self, vfs: &dyn Vfs, path: &str) -> &Breaking {
        self.breaking
            .entry(path.to_ascii_lowercase())
            .or_insert_with(|| {
                destruction_of(vfs, path)
                    .map(Breaking::from)
                    .unwrap_or_default()
            })
    }

    /// The camera shakes the models that broke among `events` start (T09-201, `CDFXShaker`): where, and the numbers. A
    /// puppet that exploded as it died shakes by its model's destruction configuration too.
    pub(crate) fn shakes(
        &mut self,
        events: &[CombatFx],
        vfs: &dyn Vfs,
    ) -> Vec<(Vec3, ShakingParams)> {
        let mut out = Vec::new();
        for event in events {
            let (model, place) = match event {
                CombatFx::Broke(at) => (at.model.clone(), at.position),
                CombatFx::Death(death) => {
                    let Some(model) = self.model_of(vfs, &death.params_path) else {
                        continue;
                    };
                    (model, death.transform.transform_point3(Vec3::ZERO))
                }
                _ => continue,
            };
            let shakers = &self.breaking_of(vfs, &model).shakers;
            out.extend(shakers.iter().map(|s| (place, ShakingParams::from(s))));
        }
        out
    }

    /// The model of the puppet of the parameter file at `params`, read once.
    pub(crate) fn model_of(&mut self, vfs: &dyn Vfs, params: &str) -> Option<String> {
        self.puppets
            .entry(params.to_string())
            .or_insert_with(|| puppet_model_path(vfs, params))
            .clone()
    }

    /// The pieces that broke as they were moved (T09-201), for the game to play their models' destruction effects.
    pub(crate) fn take_broken(&mut self) -> Vec<ModelBreak> {
        self.debris.take_broken()
    }

    /// The most pieces kept, 0 for none (the Video page's "Debris pieces" row).
    pub(crate) fn set_limit(&mut self, limit: u32) {
        self.debris.set_limit(limit as usize);
    }

    /// Put a saved game's pieces back ([`Debris::restore`]), at most `limit` of them.
    pub(crate) fn restore(&mut self, pieces: Vec<Piece>, limit: u32) {
        self.set_limit(limit);
        self.debris.restore(pieces);
    }

    /// The pieces there are.
    pub(crate) fn pieces(&self) -> &[Piece] {
        self.debris.pieces()
    }

    /// Throw the pieces of every model that broke among `events` (a puppet that burst apart
    /// among them), and the tools that flew off
    /// the characters (T09-215). `poses(death, bones)` gives where the named bones of the puppet that burst were as
    /// it did (bone-to-model matrices, lower-case names): the debris its model places on a bone starts there.
    pub(crate) fn take(
        &mut self,
        events: &[CombatFx],
        vfs: &dyn Vfs,
        poses: &BonePoses,
        speeds: &DeathSpeeds,
    ) {
        for event in events {
            if let CombatFx::ToolFlew(tool) = event {
                let body = *self
                    .bodies
                    .entry(tool.model.to_ascii_lowercase())
                    .or_insert_with(|| piece_body(vfs, &tool.model).unwrap_or_default());
                self.debris.fling(
                    &tool.model,
                    tool.position,
                    tool.rotation,
                    tool.stretch,
                    tool.velocity,
                    tool.spin,
                    tool.life,
                    body,
                );
                continue;
            }
            match event {
                CombatFx::Broke(at) => self.throw(at, vfs),
                // An exploding death destroys the puppet, which plays its model's destruction
                // configuration (`DoExplode`): its body parts and flesh fly.
                CombatFx::Death(death) => {
                    if let Some(model) = self.model_of(vfs, &death.params_path) {
                        let (_, rotation, position) =
                            death.transform.to_scale_rotation_translation();
                        let mark = self.debris.thrown();
                        let mut broke = ModelBreak::new(model, position, rotation, death.stretch);
                        broke.velocity = speeds(death);
                        let mut on_bones: Vec<String> = self
                            .breaking_of(vfs, &broke.model)
                            .debris
                            .iter()
                            .map(|e| e.bone.to_ascii_lowercase())
                            .filter(|b| !b.is_empty())
                            .collect();
                        on_bones.sort();
                        on_bones.dedup();
                        if !on_bones.is_empty() {
                            broke.bones = poses(death, &on_bones);
                        }
                        self.throw(&broke, vfs);
                        // T09-303: the blast's force impulse pushes what it threw.
                        self.debris.blast(
                            mark,
                            position + Vec3::Y * BLAST_LIFT,
                            BlastPush {
                                impulse: death.impulse,
                                up_ratio: death.up_ratio,
                                hotspot: death.hotspot,
                                falloff: death.falloff,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
    }

    /// Throw the pieces of the model that broke `at`.
    fn throw(&mut self, at: &ModelBreak, vfs: &dyn Vfs) {
        if at.bare {
            return;
        }
        self.breaking_of(vfs, &at.model);
        let effects = &self.breaking[&at.model.to_ascii_lowercase()].debris;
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

    /// Let the level's force fields push the pieces for `dt` seconds (T09-415), before
    /// [`Self::draw`] moves them.
    pub(crate) fn push(&mut self, gameplay: &ss2_game::entities::GameplayWorld, dt: f32) {
        gameplay.push_debris(&mut self.debris, dt);
    }

    /// Move the pieces `dt` seconds on `world` (`water(feet, height)`: the fluid a body is in, T07-064) and add the
    /// batches that draw them to `bodies`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        world: &dyn SpatialQuery,
        water: &dyn Fn(Vec3, f32) -> Option<Soak>,
        gravity: Vec3,
        dt: f32,
        bodies: &mut Bodies,
    ) {
        self.debris.step_in_water(world, gravity, dt, water);
        self.keep_up(renderer);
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
        for (model, instances) in placed {
            self.models.push(
                renderer,
                vfs,
                model,
                &instances,
                &mut bodies.batches,
                &mut bodies.glass,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use ss2_core::math::Quat;

    use super::*;

    /// T03-099: what was read behind the loading screen is not read again in the frame the model breaks. There is
    /// no file here to read.
    #[test]
    fn a_model_prepared_ahead_breaks_without_its_file() {
        let shaker = DestructionShaker {
            hot_spot: 5.0,
            fall_off: 20.0,
            ..DestructionShaker::default()
        };
        let config = DestructionConfig {
            platform_mask: 1,
            particles: Vec::new(),
            sounds: Vec::new(),
            debris: Vec::new(),
            shakers: vec![shaker],
        };
        let vfs = ss2_vfs::MemoryVfs::new();
        let broke = |model: &str| {
            CombatFx::Broke(ModelBreak::new(model.into(), Vec3::X, Quat::IDENTITY, 1.0))
        };
        let mut view = DebrisView::default();
        view.prepare_break("Models/Crate.mdl", Some(config));
        let events = [broke("models/crate.mdl"), broke("models/other.mdl")];
        assert_eq!(view.shakes(&events, &vfs).len(), 1);
        // T03-104: nor when the level has gone back to the chapter's start.
        let mut again = view.begun_anew();
        assert_eq!(again.shakes(&events, &vfs).len(), 1);
        assert!(again.pieces().is_empty());
    }

    #[test]
    fn saved_pieces_come_back_up_to_the_limit_and_new_ones_are_told_apart() {
        let mut broke = DebrisView::default();
        for n in 0..3 {
            broke.debris.fling(
                "a.mdl",
                Vec3::Y * n as f32,
                Quat::IDENTITY,
                1.0,
                Vec3::X,
                Vec3::ZERO,
                5.0,
                PieceBody::default(),
            );
        }
        let saved = broke.pieces().to_vec();
        let mut loaded = DebrisView::default();
        loaded.restore(saved.clone(), 2);
        assert_eq!(loaded.pieces(), &saved[1..], "the newest");
        loaded.restore(saved.clone(), 20);
        loaded.debris.fling(
            "a.mdl",
            Vec3::ZERO,
            Quat::IDENTITY,
            1.0,
            Vec3::ZERO,
            Vec3::ZERO,
            5.0,
            PieceBody::default(),
        );
        assert!(loaded.pieces()[3].id > saved[2].id);
    }
}
