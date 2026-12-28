//! How long every collection of the gameplay world is (roadmap T03-108): a diagnostic for the measurement of an evening's
//! play ("what only grows"), and for tests that play a thing a thousand times over and ask that nothing piles up. Nothing here
//! changes the world. The AI clock's exact sum lives here too: it is the other half of "what an evening does to a level".

use super::GameplayWorld;

impl GameplayWorld {
    /// Every collection that lives longer than a frame, by name, with its length. The entity table's own count comes first, then
    /// the tables that are kept by entity (these must not outlive their entity), then the queues, then the script interpreter's.
    #[must_use]
    pub fn sizes(&self) -> Vec<(&'static str, usize)> {
        use ss2_sim::World as _;
        let mut out: Vec<(&'static str, usize)> = vec![
            ("entities", self.model.world().len()),
            ("puppets", self.puppets.len()),
            ("items", self.items.len()),
            ("props", self.props.len()),
            ("corpses", self.corpses.len()),
            ("tactics", self.tactics.len()),
            ("record entities", self.record_entities.len()),
            ("entity of record", self.entity_of_record.len()),
            ("names", self.names.len()),
        ];
        macro_rules! lens {
            ($($field:ident),* $(,)?) => {
                $(out.push((stringify!($field), self.$field.len()));)*
            };
        }
        lens!(
            player_starts,
            threat_sounds,
            prop_landings,
            trigger_unsupported_targets,
            named_event_counts,
            resolved_cache,
            no_auto_aim,
            dead_patrol_ends,
            pending_explosions,
            death_bursts,
            death_velocities,
            corpse_sinks,
            water_fx,
            model_breaks,
            macro_pending,
            spawner_setups,
            spawners,
            spawner_objects,
            killers,
            zones,
            fluids,
            material_last,
            material_slow,
            bouncers,
            shakers,
            burst_shakes,
            refused_items,
            flights,
            air_wishes,
            launch_velocities,
            spawn_sources,
            spawn_source_runs,
            picked_items,
            picked_by,
            custom_data,
            gone_without_procedure,
            spawn_one_count,
            spawn_effect_files,
            delayed_spawns,
            carrier_classes,
            carrier_bodies,
            carrier_launches,
            carriers_in_flight,
            effect_events,
            death_spawners,
            prop_models,
            prop_mechanisms,
            prop_joints,
            external_joints,
            tethers,
            joint_hosts,
            motors,
            plate_feet,
            hinge_drives,
            ai_player_slots,
            replica_ids,
            replica_unmade,
            replica_burning,
            replica_looks,
            replica_own_models,
            replica_shovable,
            replica_shakes,
            death_spawned,
            spawned_by,
            last_spawned,
            players,
            item_hulls,
            model_surfaces,
            player_hulls,
            locators,
            doors,
            door_placements,
            door_bodies,
            door_collider_half_extents,
            door_resolved,
            movers,
            mover_envelopes,
            macro_idle,
            damage_reports,
            player_reports,
        );
        let optional = |v: Option<usize>| v.unwrap_or(0);
        out.push(("event log", optional(self.event_log.as_ref().map(Vec::len))));
        out.push((
            "held script events",
            optional(self.held_script_events.as_ref().map(|q| q.len())),
        ));
        out.push((
            "tap messages",
            optional(self.tap_messages.as_ref().map(Vec::len)),
        ));
        out.push((
            "tap statics",
            optional(self.tap_statics.as_ref().map(Vec::len)),
        ));
        out.push((
            "tap effects",
            optional(self.tap_effects.as_ref().map(Vec::len)),
        ));
        out.extend(self.macros.sizes());
        out
    }
}

impl GameplayWorld {
    /// Add `dt` to the AI clock ([`Self::ai_time`] in seconds), summed in `f64` so that a level left running for hours keeps
    /// the time of its steps. A clock that is not the one this sum was last rounded to was set by hand or loaded from a save (the
    /// `f64` is not saved): the sum goes on from it, however little it differs.
    pub(super) fn advance_ai_clock(&mut self, dt: f32) {
        if (self.ai_clock as f32).to_bits() != self.ai_time.to_bits() {
            self.ai_clock = f64::from(self.ai_time);
        }
        self.ai_clock += f64::from(dt);
        self.ai_time = self.ai_clock as f32;
    }

    /// The AI clock, seconds.
    #[must_use]
    pub fn ai_seconds(&self) -> f32 {
        self.ai_time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T03-108: ten hours of steps of a sixtieth of a second, as a level left running overnight takes them, add up to ten hours.
    /// With the `f32` sum the clock was 45 seconds off at four hours and over ten minutes off at eight (it drifts both ways, up to 2 per cent).
    #[test]
    fn the_ai_clock_keeps_the_time_of_a_level_left_running_for_ten_hours() {
        let mut world = GameplayWorld::new();
        let dt = 1.0_f32 / 60.0;
        let mut checked = [false; 3];
        for step in 1..=(10 * 3600 * 60_u64) {
            world.advance_ai_clock(dt);
            let hours = step / (3600 * 60);
            if step % (3600 * 60) == 0 && matches!(hours, 1 | 5 | 10) {
                let want = step as f64 / 60.0;
                let got = f64::from(world.ai_seconds());
                assert!(
                    (got - want).abs() < 0.01 + want * 1e-6,
                    "after {hours} h: {got} instead of {want}"
                );
                checked[[1, 5, 10].iter().position(|h| *h == hours).unwrap()] = true;
            }
        }
        assert_eq!(checked, [true; 3]);
    }

    /// A clock that was loaded (or moved by a second at once) is the new start of the sum.
    #[test]
    fn a_clock_that_was_set_goes_on_from_where_it_was_set() {
        let mut world = GameplayWorld::new();
        for _ in 0..600 {
            world.advance_ai_clock(0.1);
        }
        world.ai_time += 1.0;
        world.advance_ai_clock(0.1);
        assert!(
            (world.ai_seconds() - 61.1).abs() < 0.001,
            "{}",
            world.ai_seconds()
        );
        // However little it was moved: a save made in a level's first moments, loaded into a new world.
        let mut loaded = GameplayWorld::new();
        loaded.ai_time = 0.3;
        loaded.advance_ai_clock(0.1);
        assert!(
            (loaded.ai_seconds() - 0.4).abs() < 1e-6,
            "{}",
            loaded.ai_seconds()
        );
    }
}
