//! What a puppet plays as long as it lives (roadmap T09-900): the wound-up rhino's key turns, so do the rotor on the back
//! of the flying commander and those of the helicopters, ZumZum beats his wings and the villagers blink.
//!
//! **Read from the original:** when a puppet is made (or loaded) its animations are cleared, and then the clip that the
//! term `Alive` of its model's animation scheme stands for is started, looping; without such a term the clip of that name.
//! One of several is drawn by weight (the villagers have four ways to blink). A model without the clip plays none.
//! What the puppet does afterwards is laid over it, clip by clip, each for the bones it has keys for only: so the clip shows
//! where nothing else moves the model. A puppet that walks starts its idle clip right after; one that does not (an
//! aircraft, a turret) plays nothing more by itself.
//!
//! **Different here:** a knock-out ends the clip and so does a seat on something ridden, as in the original; there a blow
//! with a melee attack and a leap end it too, for good, and here it goes on. Which of several is drawn follows from the
//! puppet's number, not from the original's random numbers. A dead body plays none; what ends the clip there in the original was
//! not found.

use ss2_sim::EntityId;
use ss2_vfs::Vfs;
use ss2_world::scene::SkinnedModelData;

/// The term of the animation scheme.
const ALIVE: &str = "Alive";

/// The clips a model's puppets draw from: the weight of each and which of the model's animations it is, if it has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Life(Vec<(u32, Option<u32>)>);

impl Life {
    /// Those of the model at `model_path`, which `skinned` was built from.
    pub(crate) fn read(vfs: &dyn Vfs, model_path: &str, skinned: &SkinnedModelData) -> Self {
        let names = ss2_game::model_clips::scheme_names(vfs, model_path, ALIVE);
        Self::of(&names, skinned)
    }

    /// The clips `names`, with their weights, among the animations of `skinned`.
    pub(crate) fn of(names: &[(u32, String)], skinned: &SkinnedModelData) -> Self {
        let clip = |name: &str| {
            let mut all = skinned.animations.iter();
            let at = all.position(|a| a.name.eq_ignore_ascii_case(name))?;
            u32::try_from(at).ok()
        };
        Self(names.iter().map(|(w, name)| (*w, clip(name))).collect())
    }

    /// Whether the model has one of the clips at all: a puppet or an item whose model has none plays none (T09-902).
    pub(crate) fn has_clip(&self) -> bool {
        self.0.iter().any(|(_, clip)| clip.is_some())
    }

    /// The one the puppet `id` plays: always the same, and another than its neighbour's as a rule.
    pub(crate) fn pick(&self, id: EntityId) -> Option<u32> {
        let total: u64 = self.0.iter().map(|(w, _)| u64::from(*w)).sum();
        let mixed = u64::from(id.index().wrapping_mul(0x9E37_79B9) >> 8);
        let mut left = mixed.checked_rem(total)?;
        for (weight, clip) in &self.0 {
            match left.checked_sub(u64::from(*weight)) {
                Some(rest) => left = rest,
                None => return *clip,
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_sim::EntityId;

    fn model(names: &[&str]) -> SkinnedModelData {
        let mut model = ss2_world::scene::test_skinned_bar();
        let clip = model.animations[0].clone();
        model.animations = names
            .iter()
            .map(|n| ss2_world::scene::SkeletalAnimation {
                name: (*n).to_string(),
                ..clip.clone()
            })
            .collect();
        model
    }

    fn names(all: &[(u32, &str)]) -> Vec<(u32, String)> {
        all.iter().map(|(w, n)| (*w, (*n).to_string())).collect()
    }

    #[test]
    fn a_model_plays_the_clip_its_scheme_names() {
        let model = model(&["Idle", "Key_Rotate"]);
        let id = EntityId::new(7, 0);
        assert_eq!(
            Life::of(&names(&[(1, "Key_Rotate")]), &model).pick(id),
            Some(1)
        );
        // No scheme has the term and the model has no clip of its name.
        assert_eq!(Life::of(&names(&[(1, "Alive")]), &model).pick(id), None);
        assert_eq!(Life::default().pick(id), None);
    }

    #[test]
    fn the_villagers_do_not_all_blink_alike() {
        let model = model(&["Idle", "A", "B", "C", "D"]);
        let life = Life::of(&names(&[(1, "A"), (1, "B"), (1, "C"), (1, "D")]), &model);
        let mut seen = [0; 5];
        for i in 0..400 {
            let id = EntityId::new(i, 0);
            assert_eq!(life.pick(id), life.pick(id));
            seen[life.pick(id).unwrap() as usize] += 1;
        }
        assert_eq!(seen[0], 0);
        assert!(seen[1..].iter().all(|n| (60..=140).contains(n)), "{seen:?}");
    }
}
