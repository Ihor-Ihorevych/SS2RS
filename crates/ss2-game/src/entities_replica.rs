//! What a co-op replica takes from the host's world and puts into its own (T08-036).
//!
//! This is the world half of [`crate::coop_replication`]: it reads the dynamic state of a
//! [`GameplayWorld`] into plain values ([`WorldNet`]) and writes such values back into another
//! world of the same level. The bytes are the other module's business. It lives under `entities`
//! because the state it touches is private to that module.
//!
//! What crosses: puppets (placement, health, alive, hidden, animation intent and the movement
//! animation), the bodies, item pickups, props, the phase of the breakable static models, doors,
//! animated movers and the numbers of the level's progress. An entity the host made later than the
//! level start (a spawner's copy) has no counterpart on the replica: it is made there from the
//! same spawner's template ([`GameplayWorld::replica_find_or_make`]), and the two ids are tied
//! together in [`GameplayWorld::replica_ids`]. An entity the host no longer has is removed here.
//!
//! **Stand-ins:** a prop's hulls, a door's hulls and the bodies' physics stay where the replica's
//! own world put them; the spawnee of a spawner with several templates takes the template whose
//! parameter file matches (the first one when none does).

use std::collections::BTreeSet;

use ss2_core::math::{Mat4, Vec3};
use ss2_sim::{EntityId, MemberKey, RecordValue};

use super::{Corpse, GameplayWorld, PuppetRuntime, moving_anim};
use crate::mechanisms::{DoorRuntime, MoverRuntime};
use crate::puppet_anim::AnimIntent;

/// A 32-bit FNV-1a of `text`: the same for the host and the replica.
#[must_use]
pub fn kind_hash(text: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in text.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// One puppet as the host has it.
#[derive(Clone, Debug, PartialEq)]
pub struct PuppetNet {
    /// The host's entity.
    pub id: EntityId,
    /// The spawner that made it, [`EntityId::NULL`] for one the level placed.
    pub spawner: EntityId,
    /// [`kind_hash`] of its parameter file.
    pub kind: u32,
    /// Where it stands.
    pub position: Vec3,
    /// Its model-to-world matrix.
    pub transform: Mat4,
    /// Its health.
    pub health: f32,
    /// Whether it is alive.
    pub alive: bool,
    /// Whether a script hides it.
    pub hidden: bool,
    /// What its animation is about.
    pub intent: AnimIntent,
    /// Its movement animation.
    pub locomotion: moving_anim::Locomotion,
}

/// One item pickup, or one prop, as the host has it.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyNet {
    /// The host's entity.
    pub id: EntityId,
    /// The spawner that made it, [`EntityId::NULL`] for one the level placed.
    pub spawner: EntityId,
    /// Where it is.
    pub position: Vec3,
    /// Its model-to-world matrix.
    pub transform: Mat4,
    /// A prop that has been destroyed.
    pub destroyed: bool,
}

/// The level's progress numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProgressNet {
    /// The current chapter, [`EntityId::NULL`] for none.
    pub chapter: EntityId,
    /// The next level an activated chapter asked for.
    pub level_exit: Option<String>,
    /// The script counter bar.
    pub counter: Option<(i32, i32)>,
    /// The script timer: seconds left and the seconds it started with.
    pub timer: Option<(f32, f32)>,
}

/// Everything of a world a replica takes from the host.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldNet {
    /// The puppets, by id.
    pub puppets: Vec<PuppetNet>,
    /// The item pickups, by id.
    pub items: Vec<BodyNet>,
    /// The props, by id.
    pub props: Vec<BodyNet>,
    /// How many phases of each breakable static model are gone, by id.
    pub breakables: Vec<(EntityId, u16)>,
    /// The doors, by id.
    pub doors: Vec<(EntityId, DoorRuntime)>,
    /// The animated movers, by id.
    pub movers: Vec<(EntityId, MoverRuntime)>,
    /// The bodies that lie, in the order of the world.
    pub corpses: Vec<Corpse>,
    /// The level's progress.
    pub progress: ProgressNet,
}

impl GameplayWorld {
    fn spawner_of(&self, id: EntityId) -> EntityId {
        self.spawned_by.get(&id).copied().unwrap_or(EntityId::NULL)
    }

    /// The dynamic state of this world, for a replica ([`WorldNet`]).
    #[must_use]
    pub fn replica_capture(&self) -> WorldNet {
        let puppets = self
            .puppets
            .iter()
            .map(|(&id, p)| PuppetNet {
                id,
                spawner: self.spawner_of(id),
                kind: p.params_path.as_deref().map_or(0, kind_hash),
                position: p.position,
                transform: p.model_transform,
                health: p.health,
                alive: p.alive,
                hidden: p.hidden,
                intent: p.anim,
                locomotion: p.locomotion.clone(),
            })
            .collect();
        let items = self
            .items
            .iter()
            .map(|(&id, i)| BodyNet {
                id,
                spawner: self.spawner_of(id),
                position: i.position,
                transform: i.model_transform,
                destroyed: false,
            })
            .collect();
        let props = self
            .props
            .iter()
            .map(|(&id, p)| BodyNet {
                id,
                spawner: self.spawner_of(id),
                position: p.position,
                transform: p.model_transform,
                destroyed: p.destroyed,
            })
            .collect();
        let breakables = self
            .scenery
            .roster
            .iter()
            .filter(|(_, s)| s.phase() > 0)
            .map(|(&id, s)| (id, u16::try_from(s.phase()).unwrap_or(u16::MAX)))
            .collect();
        WorldNet {
            puppets,
            items,
            props,
            breakables,
            doors: self.doors.iter().map(|(&id, d)| (id, *d)).collect(),
            movers: self.movers.iter().map(|(&id, m)| (id, *m)).collect(),
            corpses: self.corpses.clone(),
            progress: ProgressNet {
                chapter: self.chapters.current.unwrap_or(EntityId::NULL),
                level_exit: self.chapters.level_exit.clone(),
                counter: self.counter,
                timer: self.timer.map(|left| (left, self.timer_total)),
            },
        }
    }

    /// The local entity standing for the host's `host` entity, made from the template of the
    /// spawner that made it when the replica has none yet. `None` when it cannot be made.
    fn replica_find_or_make(
        &mut self,
        host: EntityId,
        spawner: EntityId,
        kind: u32,
        position: Vec3,
        transform: &Mat4,
    ) -> Option<EntityId> {
        if let Some(&local) = self.replica_ids.get(&host.to_u64()) {
            return Some(local);
        }
        if spawner.is_null() {
            // Placed by the level: both worlds numbered it the same.
            return Some(host);
        }
        let setup = self.spawner_setups.get(&spawner)?;
        let mut candidates = vec![std::sync::Arc::clone(&setup.template)];
        if let Some(multi) = &setup.extras.multi {
            candidates.extend(
                multi
                    .templates
                    .iter()
                    .map(|(r, _)| std::sync::Arc::clone(r)),
            );
        }
        let key = MemberKey::named("SPuppetEntity", "en_pppPuppetParams");
        let template = candidates
            .iter()
            .find(|r| {
                kind != 0
                    && matches!(r.find(&key), Some(RecordValue::Text(t)) if kind_hash(t) == kind)
            })
            .or_else(|| candidates.first())
            .cloned()?;
        let (_, rotation, _) = transform.to_scale_rotation_translation();
        let local = self.spawn_copy(&template, position, rotation.to_array())?;
        self.spawned_by.insert(local, spawner);
        self.replica_ids.insert(host.to_u64(), local);
        Some(local)
    }

    /// Makes this world look like `net` (a [`replica_capture`](Self::replica_capture) of the
    /// host's); what is no longer in it goes, what is new is made. Returns how many entities it
    /// could not place.
    pub fn replica_apply(&mut self, net: &WorldNet) -> usize {
        let mut missed = 0;
        missed += self.replica_apply_puppets(&net.puppets);
        missed += self.replica_apply_items(&net.items);
        missed += self.replica_apply_props(&net.props);
        self.replica_apply_scenery(&net.breakables);
        for (id, door) in &net.doors {
            if let Some(d) = self.doors.get_mut(id) {
                *d = *door;
            }
        }
        for (id, mover) in &net.movers {
            if let Some(m) = self.movers.get_mut(id) {
                *m = *mover;
            }
        }
        self.corpses.clone_from(&net.corpses);
        self.chapters.current = (!net.progress.chapter.is_null()).then_some(net.progress.chapter);
        self.chapters
            .level_exit
            .clone_from(&net.progress.level_exit);
        self.counter = net.progress.counter;
        self.timer = net.progress.timer.map(|(left, _)| left);
        self.timer_total = net.progress.timer.map_or(0.0, |(_, total)| total);
        missed
    }

    fn replica_apply_puppets(&mut self, puppets: &[PuppetNet]) -> usize {
        let mut missed = 0;
        let mut seen = BTreeSet::new();
        for n in puppets {
            let Some(local) =
                self.replica_find_or_make(n.id, n.spawner, n.kind, n.position, &n.transform)
            else {
                missed += 1;
                continue;
            };
            let Some(p) = self.puppets.get_mut(&local) else {
                missed += 1;
                continue;
            };
            seen.insert(local);
            apply_puppet(p, n);
        }
        let gone: Vec<EntityId> = self
            .puppets
            .keys()
            .filter(|id| !seen.contains(id))
            .copied()
            .collect();
        if !gone.is_empty() {
            for id in &gone {
                self.puppets.remove(id);
                let _ = self.model.destroy(*id);
            }
            self.roster_serial += 1;
            self.replica_ids.retain(|_, local| !gone.contains(local));
        }
        missed
    }

    fn replica_apply_items(&mut self, items: &[BodyNet]) -> usize {
        let mut missed = 0;
        let mut seen = BTreeSet::new();
        let mut changed = false;
        for n in items {
            let Some(local) =
                self.replica_find_or_make(n.id, n.spawner, 0, n.position, &n.transform)
            else {
                missed += 1;
                continue;
            };
            let Some(item) = self.items.get_mut(&local) else {
                missed += 1;
                continue;
            };
            seen.insert(local);
            if item.position != n.position || item.model_transform != n.transform {
                item.position = n.position;
                item.model_transform = n.transform;
                changed = true;
            }
        }
        let gone: Vec<EntityId> = self
            .items
            .keys()
            .filter(|id| !seen.contains(id))
            .copied()
            .collect();
        for id in &gone {
            self.items.remove(id);
            self.picked_items.insert(*id);
            let _ = self.model.destroy(*id);
            changed = true;
        }
        if !gone.is_empty() {
            self.replica_ids.retain(|_, local| !gone.contains(local));
        }
        if changed {
            self.items_revision += 1;
        }
        missed
    }

    fn replica_apply_props(&mut self, props: &[BodyNet]) -> usize {
        let mut missed = 0;
        let mut changed = false;
        for n in props {
            let Some(local) =
                self.replica_find_or_make(n.id, n.spawner, 0, n.position, &n.transform)
            else {
                missed += 1;
                continue;
            };
            let Some(prop) = self.props.get_mut(&local) else {
                missed += 1;
                continue;
            };
            if prop.position != n.position
                || prop.model_transform != n.transform
                || prop.destroyed != n.destroyed
            {
                prop.position = n.position;
                prop.model_transform = n.transform;
                prop.destroyed = n.destroyed;
                changed = true;
            }
        }
        if changed {
            self.props_revision += 1;
        }
        missed
    }

    fn replica_apply_scenery(&mut self, breakables: &[(EntityId, u16)]) {
        for &(id, phase) in breakables {
            for _ in 0..8 {
                if self.static_phase(id) >= usize::from(phase) || !self.break_static(id, false) {
                    break;
                }
                self.process_static_breaks();
            }
        }
    }
}

fn apply_puppet(p: &mut PuppetRuntime, n: &PuppetNet) {
    p.position = n.position;
    p.model_transform = n.transform;
    p.health = n.health;
    p.alive = n.alive;
    p.hidden = n.hidden;
    p.anim = n.intent;
    p.locomotion.clone_from(&n.locomotion);
}

impl GameplayWorld {
    /// The replica's own cosmetic step between two snapshots: the clips of the puppets go on
    /// playing, so a body does not stand still for the 33 ms to the next snapshot.
    pub fn replica_advance(&mut self, dt: f32) {
        for p in self.puppets.values_mut() {
            p.locomotion.advance(dt);
        }
    }
}
