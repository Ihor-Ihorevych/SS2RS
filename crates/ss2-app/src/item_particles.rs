//! The glow of an item lying in the world (T09-273): the effect its model's particle scheme names for `Alive` (the
//! item wrappers' `Items/Schemes/*_Particles.scp`: a flare of the family's colour), running at the item's place for
//! as long as the item is there. The original starts it as the item is made, on the model and not on the bone that
//! turns (so it does not circle with the prop), and stops it as the item is taken; it shows nothing more at that
//! moment (the model's `Pickup` sound is all, `crate::player_sound`). Its stretch is 1 whatever the model's.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::math::{Mat4, Vec3};
use ss2_format_fx::pfx::Effect;
use ss2_format_mat::inline_effect;
use ss2_game::combat_fx_data::model_effects;
use ss2_game::entities::GameplayWorld;
use ss2_particles::{EffectHandle, Owner, ParticleSystem, Placement};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};

use crate::particles_view::{EffectFiles, load_file};

/// The event of an item model's particle scheme that plays while the item lies there.
const ALIVE: &str = "Alive";

/// The effects of the level's items.
#[derive(Default)]
pub(crate) struct ItemParticles {
    /// By item model path; a model with no such effect is not here.
    effects: BTreeMap<String, Arc<Effect>>,
    /// The effect running on each item in the world.
    live: BTreeMap<EntityId, EffectHandle>,
}

#[cfg(test)]
impl ItemParticles {
    /// What was read of the items, written out (T02-048).
    pub(crate) fn fingerprint(&self, out: &mut dyn std::fmt::Write) -> std::fmt::Result {
        write!(out, "{:?}", self.effects)
    }
}

/// The effect the item model at `model_path` shows while it lies there.
fn alive_effect(files: &mut EffectFiles, vfs: &dyn Vfs, model_path: &str) -> Option<Arc<Effect>> {
    let bytes = vfs.read(&VfsPath::new(model_path).ok()?).ok()?;
    let alternatives = match model_effects(vfs, &bytes, ALIVE) {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!(model = model_path, "item effect: {e}");
            return None;
        }
    };
    // Every retail item scheme has one alternative.
    let first = alternatives.first()?;
    // One model keeps its glow inside itself instead of naming a `.pfx`.
    let Some(id) = inline_effect(&first.effect) else {
        return load_file(files, vfs, &first.effect);
    };
    match Effect::from_object(&bytes, id) {
        Ok(effect) => Some(Arc::new(effect)),
        Err(e) => {
            tracing::warn!(model = model_path, "item effect: {e}");
            None
        }
    }
}

/// The effect's place: that of `transform`, without its stretch.
pub(crate) fn owner_at(transform: Mat4) -> Owner {
    let (_, rotation, position) = transform.to_scale_rotation_translation();
    Owner {
        placement: Placement {
            position: if position.is_finite() {
                position
            } else {
                Vec3::ZERO
            },
            rotation: rotation.normalize(),
        },
        ..Owner::default()
    }
}

impl ItemParticles {
    /// Read the effects of the item models `models` (the level's items' and its spawners' templates',
    /// [`GameplayWorld::item_model_paths`]).
    pub(crate) fn load(models: BTreeSet<String>, files: &mut EffectFiles, vfs: &dyn Vfs) -> Self {
        let effects = models
            .into_iter()
            .filter_map(|m| alive_effect(files, vfs, &m).map(|e| (m, e)))
            .collect();
        Self {
            effects,
            live: BTreeMap::new(),
        }
    }

    /// The effects read.
    pub(crate) fn effects(&self) -> impl Iterator<Item = &Arc<Effect>> {
        self.effects.values()
    }

    /// Start an effect for every item that is new, move the others' with their items and take away those of the
    /// items gone.
    pub(crate) fn sync(&mut self, gameplay: &GameplayWorld, system: &mut ParticleSystem) {
        let items = gameplay
            .alive_items()
            .filter_map(|i| Some((i.entity, i.model_path.as_deref()?, i.drawn_transform())));
        self.follow(items, system);
    }

    /// Leave out the glow of each item whose vis group `drawn` says is not drawn (`groups` is the group of each item
    /// that is in one), and put it back for the rest.
    pub(crate) fn hide(
        &self,
        system: &mut ParticleSystem,
        groups: &BTreeMap<EntityId, usize>,
        drawn: &[bool],
    ) {
        for (entity, &handle) in &self.live {
            let off = groups
                .get(entity)
                .is_some_and(|&g| drawn.get(g) == Some(&false));
            system.set_hidden(handle, off);
        }
    }

    fn follow<'a>(
        &mut self,
        items: impl Iterator<Item = (EntityId, &'a str, Mat4)>,
        system: &mut ParticleSystem,
    ) {
        let mut gone = std::mem::take(&mut self.live);
        for (entity, model, transform) in items {
            let Some(effect) = self.effects.get(model) else {
                continue;
            };
            let owner = owner_at(transform);
            let handle = gone.remove(&entity).unwrap_or_else(|| {
                let seed = u64::from(entity.index());
                system.spawn(effect.clone(), owner, 1.0, seed, true, false)
            });
            system.set_owner(handle, owner);
            self.live.insert(entity, handle);
        }
        for handle in gone.into_values() {
            system.remove(handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat_particles::tests::effect;
    use ss2_particles::SystemConfig;

    /// Data-gated: the helicopter's rockets keep their glow inside their own model file.
    #[test]
    fn a_glow_stored_in_the_item_s_own_model_is_loaded() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let effect = alive_effect(
            &mut EffectFiles::default(),
            &vfs,
            "Content/SeriousSam2/Models/Items/Ammo/HelicopterRockets.mdl",
        )
        .expect("an Alive effect");
        assert_eq!(effect.particle_effects.len(), 5);
    }

    /// T03-109: nothing but the model knows of such an effect, and its picture has to be read before play too.
    #[test]
    fn the_picture_of_a_glow_in_an_item_s_own_model_is_looked_for() {
        let mut glow = effect(1, 0.0, 10.0, 1.0);
        glow.particle_effects[0].texture.texture = Some("Flares/Star_02.tex".into());
        let particles = ItemParticles {
            effects: BTreeMap::from([("rockets.mdl".to_string(), Arc::new(glow))]),
            live: BTreeMap::new(),
        };
        let paths = crate::particles_view::picture_paths(&EffectFiles::new(), &particles);
        assert_eq!(paths, BTreeSet::from(["flares/star_02.tex".to_string()]));
    }

    #[test]
    fn an_item_keeps_one_effect_until_it_is_gone() {
        let effect = Arc::new(effect(1, 0.0, 10.0, 1.0));
        let mut particles = ItemParticles {
            effects: BTreeMap::from([("glowing".to_string(), effect)]),
            live: BTreeMap::new(),
        };
        let mut system = ParticleSystem::new(SystemConfig::default());
        let (a, b) = (EntityId::new(1, 0), EntityId::new(2, 0));
        let at = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        let both = [(a, "glowing", at), (b, "dull", at)];
        particles.follow(both.into_iter(), &mut system);
        particles.follow(both.into_iter(), &mut system);
        assert_eq!(system.len(), 1, "one per item whose model has an effect");
        particles.follow(std::iter::empty(), &mut system);
        assert_eq!(system.len(), 0, "taken with the item");
    }

    #[test]
    fn the_glow_of_an_item_in_a_hidden_vis_group_is_left_out() {
        let effect = Arc::new(effect(1, 0.0, 10.0, 1.0));
        let mut particles = ItemParticles {
            effects: BTreeMap::from([("glowing".to_string(), effect)]),
            live: BTreeMap::new(),
        };
        let mut system = ParticleSystem::new(SystemConfig::default());
        let (a, b) = (EntityId::new(1, 0), EntityId::new(2, 0));
        let at = Mat4::from_translation(Vec3::new(0.0, 0.0, -10.0));
        particles.follow(
            [(a, "glowing", at), (b, "glowing", at)].into_iter(),
            &mut system,
        );
        for _ in 0..30 {
            system.update(1.0 / 60.0, Vec3::ZERO);
        }
        let camera = ss2_render_api::Camera::default();
        let vertices = |system: &mut ParticleSystem| {
            let mut frame = ss2_render_api::particles::ParticleFrame::default();
            system.build_frame(&camera, &mut frame);
            frame.vertices.len()
        };
        let both = vertices(&mut system);
        assert!(both > 0);
        // `a` is in group 1, `b` in no group: only `a` goes.
        let groups = BTreeMap::from([(a, 1)]);
        particles.hide(&mut system, &groups, &[true, false]);
        let one = vertices(&mut system);
        assert!(one > 0 && one < both, "{one} of {both}");
        particles.hide(&mut system, &groups, &[false, true]);
        assert_eq!(vertices(&mut system), both, "back when the group is seen");
    }
}
