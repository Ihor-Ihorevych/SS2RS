//! What scripts switched in the level, for the co-op clients (roadmap T08-095). A child of `entities`.
//!
//! A client runs no script, so it is told which barrier and force fields, bouncers and shakers are on, which static
//! models a script hid, what can be used, the registered boss, which characters have a health bar over them and which
//! cannot be hurt. The fields, pads and shakers are told in the order of the level, which both worlds share.

use std::collections::BTreeSet;

use ss2_sim::EntityId;

use super::GameplayWorld;

/// The state of the level's switches.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SwitchesNet {
    /// The barrier fields, then the force fields, then the bouncers that are on, a bit each.
    pub on: Vec<u8>,
    /// Each shaker: 0 at rest, else a number that changes with every start.
    pub shakes: Vec<u8>,
    /// The static models a script made disappear.
    pub hidden: Vec<EntityId>,
    /// What can be used.
    pub usage: Vec<EntityId>,
    /// The characters with a health bar over them.
    pub mini_bosses: Vec<EntityId>,
    /// The characters nothing hurts now.
    pub invulnerable: Vec<EntityId>,
    /// The registered boss and its title.
    pub boss: Option<(EntityId, String)>,
}

impl GameplayWorld {
    /// Every switch of the level that is one bit, in the order of the level.
    fn switch_bits(&mut self) -> impl Iterator<Item = &mut bool> {
        let pads = self.bouncers.values_mut().map(|b| &mut b.active);
        self.barriers.switches_mut().chain(pads)
    }

    fn shake_byte(&self, shaker: &crate::shaker::Shaker) -> u8 {
        match shaker.started_at() {
            // The bits of the start's tick; over is at rest, so that who joins late does not see an old one.
            Some(at) if !shaker.is_over(self.shake_clock) => (at * 60.0) as u64 as u8 % 255 + 1,
            _ => 0,
        }
    }

    /// The state of the switches now.
    pub(super) fn switches_net(&self) -> SwitchesNet {
        let pads = self.bouncers.values().map(|b| b.active);
        let mut on = Vec::new();
        for (i, bit) in self.barriers.switches().chain(pads).enumerate() {
            if i % 8 == 0 {
                on.push(0);
            }
            if let Some(last) = on.last_mut() {
                *last |= u8::from(bit) << (i % 8);
            }
        }
        let puppets = |pick: fn(&super::PuppetRuntime) -> bool| {
            let picked = self.puppets.values().filter(|p| pick(p));
            picked.map(|p| p.entity).collect()
        };
        SwitchesNet {
            on,
            shakes: self.shakers.values().map(|s| self.shake_byte(s)).collect(),
            hidden: self.flow.hidden.iter().copied().collect(),
            usage: self.flow.usage.iter().copied().collect(),
            mini_bosses: puppets(|p| p.script.mini_boss),
            invulnerable: puppets(|p| p.invulnerable),
            boss: self.boss().map(|(id, title)| (id, title.to_owned())),
        }
    }

    /// Put the switches as the host has them. Fields and shakers of another number are of another level and stay.
    pub(super) fn switches_follow(&mut self, net: &SwitchesNet) {
        let count = self.switch_bits().count();
        if net.on.len() == count.div_ceil(8) {
            for (i, bit) in self.switch_bits().enumerate() {
                *bit = net.on[i / 8] >> (i % 8) & 1 != 0;
            }
        }
        if net.shakes.len() == self.shakers.len() {
            let now = self.shake_clock;
            let told = std::mem::replace(&mut self.replica_shakes, net.shakes.clone());
            for (i, shaker) in self.shakers.values_mut().enumerate() {
                match net.shakes[i] {
                    0 => shaker.stop(),
                    new if told.get(i) != Some(&new) => shaker.start(now),
                    _ => {}
                }
            }
        }
        let local = |ids: &[EntityId]| -> BTreeSet<EntityId> {
            ids.iter()
                .map(|id| self.replica_local_id(id.to_u64()))
                .collect()
        };
        let (hidden, usage) = (local(&net.hidden), local(&net.usage));
        let (mini, safe) = (local(&net.mini_bosses), local(&net.invulnerable));
        let boss = net
            .boss
            .as_ref()
            .map(|(id, title)| (self.replica_local_id(id.to_u64()), title.clone()));
        self.flow.hidden = hidden;
        self.flow.usage = usage;
        for (id, puppet) in &mut self.puppets {
            puppet.script.mini_boss = mini.contains(id);
            puppet.invulnerable = safe.contains(id);
        }
        self.follow_boss(boss);
    }
}

#[cfg(test)]
#[path = "entities_switches_tests.rs"]
mod tests;
