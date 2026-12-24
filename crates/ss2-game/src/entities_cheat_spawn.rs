//! The `spawn` cheat's side of the world (roadmap T10-134): which characters the level has, and one
//! more of them, made as a spawner makes its copies.
//!
//! **Stand-in**: only the kinds the level itself uses (a spawner's template or a placed puppet) can
//! be made, because only their files are loaded and paired with a behaviour.

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_sim::{Record, RecordValue, World};

use super::{EntityId, GameplayWorld, puppet_file};

/// The name a character file is called by: its file name without the folders and the `.ep`.
fn kind_name(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let file = file.to_ascii_lowercase();
    file.strip_suffix(".ep").unwrap_or(&file).to_owned()
}

impl GameplayWorld {
    /// The level's characters by name, as records to copy; a spawner's template wins over a placed
    /// puppet.
    fn level_kinds(&self) -> BTreeMap<String, Record> {
        let mut kinds = BTreeMap::new();
        for template in self.spawner_templates() {
            if let Some(path) = puppet_file(template, "en_pppPuppetParams") {
                kinds
                    .entry(kind_name(&path))
                    .or_insert_with(|| template.clone());
            }
        }
        for puppet in self.puppets.values() {
            let Some(path) = puppet.params_path.as_deref() else {
                continue;
            };
            let Some(class) = self
                .model
                .world()
                .class_of(puppet.entity)
                .ok()
                .and_then(|c| self.model.world().registry().class_name(c))
            else {
                continue;
            };
            kinds.entry(kind_name(path)).or_insert_with(|| {
                let mut record = Record::new(0, class).member(
                    "SPuppetEntity",
                    "en_pppPuppetParams",
                    RecordValue::Text(path.to_owned()),
                );
                if let Some(behavior) = &puppet.behavior_path {
                    record = record.member(
                        "SPuppetEntity",
                        "en_pcbCharacterBehavior",
                        RecordValue::Text(behavior.clone()),
                    );
                }
                // A null link: a puppet placed without a behaviour stays without one.
                if puppet.passive {
                    record = record.member(
                        "SPuppetProperties",
                        "ep_pcbCharacterBehavior",
                        RecordValue::Ref(None),
                    );
                }
                // What the placed record said of itself: full health, its armour, its side.
                let health = self.property_f32(puppet.entity, "health_max") as i64;
                let armor = self.property_f32(puppet.entity, "armor_max") as i64;
                let side = i64::from(self.property_i32(puppet.entity, "alignment"));
                for (name, value) in [
                    ("en_slHealth", health),
                    ("en_slHealthMax", health),
                    ("en_slArmor", armor),
                    ("en_slArmorMax", armor),
                    ("en_baAlignment", side),
                ] {
                    record = record.member("SPuppetEntity", name, RecordValue::Int(value));
                }
                record
            });
        }
        kinds
    }

    /// The names [`Self::cheat_spawn`] knows in this level, in order.
    #[must_use]
    pub fn cheat_spawn_names(&self) -> Vec<String> {
        self.level_kinds().into_keys().collect()
    }

    /// Make one `name` (a character file's name, or the entity class of one of the level's
    /// characters) at `position`, turned by `rotation`, and let it fall to the floor. `None`: the
    /// level has no such character, or it could not be made.
    pub fn cheat_spawn(&mut self, name: &str, position: Vec3, rotation: Quat) -> Option<EntityId> {
        let name = kind_name(name);
        let mut kinds = self.level_kinds();
        let record = match kinds.remove(&name) {
            Some(record) => record,
            None => kinds
                .into_values()
                .find(|r| r.class.eq_ignore_ascii_case(&name))?,
        };
        let id = self.spawn_copy(&record, position, rotation.to_array())?;
        // A flier stays where it is made.
        if self.puppets.get(&id).is_some_and(|p| !p.flies()) {
            self.launch_puppet(id, Vec3::ZERO, true);
        }
        Some(id)
    }
}

#[cfg(test)]
#[path = "entities_cheat_spawn_tests.rs"]
mod tests;
