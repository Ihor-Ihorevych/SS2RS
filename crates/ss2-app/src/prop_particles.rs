//! The effects a prop's own animation plays for as long as the prop is there (T09-924): the flame at the tip of the
//! matches of `2_5_land_of_giants` and the burning rabbit of `7_2`. The original starts the "looping life animation" of
//! a prop's record as it makes the prop, and an effect event of a looping clip is an effect at a slot of the model, as
//! with characters and static models ([`crate::puppet_effects`]); it goes where the prop goes, in a hand and thrown too,
//! and has the size it is authored with. **Chosen here**: only effects that do not end by themselves are played (no
//! prop has another), and what a prop breaks into plays none.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::math::Mat4;
use ss2_format_fx::pfx::Effect;
use ss2_game::entities::GameplayWorld;
use ss2_particles::{EffectHandle, ParticleSystem};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};

use crate::item_particles::owner_at;
use crate::particles_view::{EffectFiles, load_file};
use crate::puppet_effects::{EFFECT_EVENT, PuppetModel, find_lasting, held_slot, table_of};

/// An effect and where on the model it is.
type AtSlot = (Mat4, Arc<Effect>);

/// The effects of the level's props.
#[derive(Default)]
pub(crate) struct PropParticles {
    /// By the prop's model file and life animation; a pair that plays nothing is not here.
    effects: BTreeMap<(String, String), Vec<AtSlot>>,
    /// What runs on each prop, in the order of its effects.
    live: BTreeMap<EntityId, Vec<EffectHandle>>,
}

/// What a prop with the model file `path` plays while its animation `life` runs.
fn effects_of(path: &str, life: &str, files: &mut EffectFiles, vfs: &dyn Vfs) -> Vec<AtSlot> {
    let Ok(file) = VfsPath::new(path) else {
        return Vec::new();
    };
    // Most props have no such event, and a model that has one names the event's class.
    let names_it = vfs.read(&file).is_ok_and(|bytes| {
        bytes
            .windows(EFFECT_EVENT.len())
            .any(|w| w == EFFECT_EVENT.as_bytes())
    });
    if !names_it {
        return Vec::new();
    }
    let table = PuppetModel::read(vfs, path).and_then(|model| table_of(vfs, &model));
    let mut table = match table {
        Ok(table) => table,
        Err(e) => {
            tracing::warn!(error = %e, "prop effects not read");
            return Vec::new();
        }
    };
    find_lasting(&mut table, files, vfs);
    let cues = table.remove(&life.to_ascii_lowercase()).unwrap_or_default();
    cues.iter()
        .filter(|cue| cue.lasts)
        .filter_map(|cue| {
            let effect = load_file(files, vfs, &cue.effects.first()?.effect)?;
            Some((held_slot(vfs, &file, &cue.slot)?, effect))
        })
        .collect()
}

impl PropParticles {
    /// Read what the props play whose model file and life animation are in `kinds`
    /// ([`GameplayWorld::prop_life_animations`]).
    pub(crate) fn load(
        kinds: BTreeSet<(String, String)>,
        files: &mut EffectFiles,
        vfs: &dyn Vfs,
    ) -> Self {
        let effects = kinds
            .into_iter()
            .filter_map(|(model, life)| {
                let effects = effects_of(&model, &life, files, vfs);
                (!effects.is_empty()).then_some(((model, life), effects))
            })
            .collect();
        Self {
            effects,
            live: BTreeMap::new(),
        }
    }

    /// Start the effects of every prop that is new, move the others' with their props and end those of the props gone.
    pub(crate) fn sync(&mut self, gameplay: &GameplayWorld, system: &mut ParticleSystem) {
        if self.effects.is_empty() {
            return;
        }
        let props = gameplay.alive_props().filter_map(|p| {
            let kind = (p.model_path.clone()?, p.life_animation()?.to_owned());
            Some((p.entity, kind, p.model_transform))
        });
        self.follow(props, system);
    }

    fn follow(
        &mut self,
        props: impl Iterator<Item = (EntityId, (String, String), Mat4)>,
        system: &mut ParticleSystem,
    ) {
        let mut gone = std::mem::take(&mut self.live);
        for (entity, kind, transform) in props {
            let Some(effects) = self.effects.get(&kind) else {
                continue;
            };
            let handles = gone.remove(&entity).unwrap_or_else(|| {
                let seed = u64::from(entity.index());
                (effects.iter())
                    .map(|(slot, effect)| {
                        let owner = owner_at(transform * *slot);
                        system.spawn(effect.clone(), owner, 1.0, seed, true, false)
                    })
                    .collect()
            });
            for (&handle, (slot, _)) in handles.iter().zip(effects) {
                system.set_owner(handle, owner_at(transform * *slot));
            }
            self.live.insert(entity, handles);
        }
        // The flame goes out; its last particles die by themselves.
        for handle in gone.into_values().flatten() {
            system.terminate(handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat_particles::tests::effect;
    use ss2_core::math::Vec3;
    use ss2_particles::SystemConfig;

    #[test]
    fn a_flame_stays_at_the_tip_of_its_prop_until_the_prop_is_gone() {
        let kind = |life: &str| ("match.mdl".to_string(), life.to_string());
        let tip = Mat4::from_translation(Vec3::Y);
        let flame = Arc::new(effect(1, 0.0, 10.0, 1.0));
        let mut particles = PropParticles {
            effects: BTreeMap::from([(kind("Default"), vec![(tip, flame)])]),
            live: BTreeMap::new(),
        };
        let mut system = ParticleSystem::new(SystemConfig::default());
        let (a, b) = (EntityId::new(1, 0), EntityId::new(2, 0));
        // Three times as big, and carried off.
        for x in [0.0, 5.0] {
            let at =
                Mat4::from_translation(Vec3::new(x, 0.0, 0.0)) * Mat4::from_scale(Vec3::splat(3.0));
            particles.follow(
                [(a, kind("Default"), at), (b, kind("Other"), at)].into_iter(),
                &mut system,
            );
            assert_eq!(system.len(), 1, "one per prop that plays the clip");
            let tip_now = owner_at(at * tip).placement.position;
            assert!(tip_now.distance(Vec3::new(x, 3.0, 0.0)) < 1e-5, "{tip_now}");
        }
        particles.follow(std::iter::empty(), &mut system);
        assert!(particles.live.is_empty());
    }

    /// Data-gated: the match of `2_5_land_of_giants` burns at its tip.
    #[test]
    fn the_match_burns() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let effects = effects_of(
            "Content/SeriousSam2/Models/Levels/01_Mdigbo/Objects/Fire holder_01/Fire holder_prop.mdl",
            "Default",
            &mut EffectFiles::default(),
            &vfs,
        );
        assert_eq!(effects.len(), 1);
        let tip = effects[0].0.w_axis.truncate();
        assert!(tip.y > 1.0 && tip.x.abs() < 0.1, "{tip}");
    }
}
