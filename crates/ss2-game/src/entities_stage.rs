//! A bare stage for whole characters (tests only, roadmap T09-868): a world that knows the
//! characters and the spawners of a level and nothing else of it, and one of them made on it.

use ss2_core::math::{Quat, Vec3};
use ss2_sim::wld_records::{ParsedWld, mount_objects_in, spawner_objects_in, world_records_in};
use ss2_sim::{MemberKey, Record, RecordValue};

use super::{EntityId, GameplayWorld, puppet_file};

/// Whether `record` is a character.
pub(crate) fn is_character(record: &Record) -> bool {
    puppet_file(record, "en_pppPuppetParams").is_some()
}

impl GameplayWorld {
    /// The characters and spawners of the level `wld`, none of them alive or started, and the
    /// characters' records.
    pub(crate) fn stage(wld: &ParsedWld<'_>) -> (Self, Vec<Record>) {
        let mut world = Self::new();
        let records = world_records_in(wld).expect("a world");
        world.set_spawner_objects(spawner_objects_in(wld).unwrap_or_default());
        world.set_mount_objects(&mount_objects_in(wld).unwrap_or_default());
        let kept: Vec<Record> = records
            .into_iter()
            .filter(|r| is_character(r) || r.class == "SSpawnerEntity")
            .map(|mut r| {
                r.parent = None;
                r
            })
            .collect();
        let report = world.spawn_records(&kept);
        world.collect_boss_data(wld, &kept, &report);
        (world, kept.into_iter().filter(is_character).collect())
    }

    /// Nobody of those the level itself has placed stands on the stage any more (they were needed
    /// for their files to be read).
    pub(crate) fn clear_stage(&mut self) {
        self.puppets.clear();
        self.rides.forget_waiting();
    }

    /// One character made from `template` as a spawner makes its copies.
    pub(crate) fn stage_one(
        &mut self,
        template: &Record,
        at: Vec3,
        rotation: Quat,
    ) -> Option<EntityId> {
        let id = self.spawn_copy(template, at, rotation.to_array())?;
        if self.puppets.get(&id).is_some_and(|p| !p.flies()) {
            self.launch_puppet(id, Vec3::ZERO, true);
        }
        Some(id)
    }

    /// The records the spawners of the level make their copies from (tests only).
    pub(crate) fn spawner_template_records(&self) -> Vec<Record> {
        self.spawner_setups
            .values()
            .map(|setup| (*setup.template).clone())
            .collect()
    }

    /// The riders `record` is placed with: parameter file, behaviour file and seat.
    pub(crate) fn placed_riders(&self, record: &Record) -> Vec<(String, Option<String>, String)> {
        match record.find(&MemberKey::named("SPuppetEntity", "en_hcpInstanceMounts")) {
            Some(RecordValue::Ref(Some(list))) => self.rides.placed_with(*list),
            _ => Vec::new(),
        }
    }
}
