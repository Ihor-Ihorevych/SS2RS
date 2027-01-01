//! What a co-op replica takes from the host's world and puts into its own (T08-036).
//!
//! This is the world half of [`crate::play::coop_replication`]: it reads the dynamic state of a
//! [`GameplayWorld`] into plain values ([`WorldNet`]) and writes such values back into another
//! world of the same level. The bytes are the other module's business. It lives under `entities`
//! because the state it touches is private to that module.
//!
//! What crosses: puppets (placement, health, alive, hidden, animation intent and the movement
//! animation), the bodies, item pickups, props, the phase of the breakable static models, doors,
//! animated movers and the numbers of the level's progress. An entity the host made later than the
//! level start (a spawner's copy) has no counterpart on the replica: it is made there from the
//! same spawner's template (`replica_find_or_make`), and the two ids are tied
//! together in `replica_ids`. An entity the host no longer has is removed here.
//!
//! **Stand-ins:** the bodies' physics stay where the replica's own world put them; the spawnee of a
//! spawner with several templates takes the template whose parameter file matches (the first one when
//! none does).

use std::collections::BTreeSet;

use ss2_core::math::{Mat4, Vec3};
use ss2_sim::{EntityId, MemberKey, Record, RecordValue};

use super::{Corpse, GameplayWorld, PuppetRuntime, moving_anim};
use crate::mechanisms::{DoorRuntime, MoverRuntime};
use crate::model_clips::params_file;
use crate::puppet_anim::AnimIntent;

/// A 32-bit FNV-1a of `text`: the same for the host and the replica.
/// The most host entities a replica makes copies of: a broken or hostile host cannot grow its world without end.
const MAX_REPLICA_MADE: usize = 32_768;
/// T08-161: of how many kinds of spawnee that this world cannot make it is said so in the log.
const MAX_UNMADE_TOLD: usize = 256;

/// The highest player slot a snapshot can say a puppet looks at (three bits, with none).
pub const MAX_LOOK_SLOT: u8 = 6;

#[must_use]
pub fn kind_hash(text: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in text.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// The [`kind_hash`] of a template's parameter file as a puppet made from it reports it (0 for a
/// template with none, as a puppet without one reports).
fn template_kind(template: &Record) -> u32 {
    match template.find(&MemberKey::named("SPuppetEntity", "en_pppPuppetParams")) {
        Some(RecordValue::File(t) | RecordValue::Text(t)) => kind_hash(t),
        _ => 0,
    }
}

/// What a co-op host copied since the last call ([`GameplayWorld::net_tap_take`]).
#[derive(Clone, Debug, Default)]
pub struct NetTapped {
    /// The sounds, with the seat each belongs to.
    pub sounds: Vec<(crate::world_sounds::WorldSound, u8)>,
    /// The voices of puppets.
    pub voices: Vec<crate::action_run::SoundRequest>,
    /// The lines scripts made players say.
    pub messages: Vec<super::ScriptMessage>,
    /// The commands scripts gave the level's sound entities (T06-015b).
    pub statics: Vec<super::StaticSoundCommand>,
    /// The one-shot effects, each with the seat whose machine shows it already (T08-093).
    pub effects: Vec<(super::spawners::EffectEvent, Option<u8>)>,
}

#[derive(Clone, Copy)]
struct QuietMark {
    sounds: (usize, usize),
    breaks: usize,
    bursts: usize,
    sinks: usize,
    flung: usize,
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
    /// T08-077: 0 when it does not burn, else its number of flames plus one (the flames are the session's, not the
    /// world's: the co-op host fills this in).
    pub burning: u8,
    /// T09-103: 0 when it looks at no player, else that player's slot plus one; a slot past [`MAX_LOOK_SLOT`] is sent
    /// as none.
    pub looks_at: u8,
    /// T08-089: the tools that show in its hands, by [`kind_hash`].
    pub tools: Vec<u32>,
    /// T08-089: how far the gun of a turret is tilted, thousandths of a radian, positive up.
    pub gun: i16,
    /// Host only (not sent): a boss, or one that attacks or plays a script; the relevancy filter
    /// (T08-051) never sends such a puppet at a reduced rate while a player is within
    /// the filter's near range of it (T08-118: far away, one that attacks is told as any far one is).
    pub urgent: bool,
    /// Host only (not sent): a boss; told at every snapshot wherever it is (T08-118).
    pub boss: bool,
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
    /// For an item a character threw: its class and model, which the replica makes it from (no spawner made it).
    pub made_as: Option<(String, Option<String>)>,
    /// For an item: the seats that took it and may not take it again (T09-052, bit `n` for seat
    /// `n`); the replica hides it for its own seat when that bit is set. 0 for a prop.
    pub taken: u8,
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
    /// The co-op portals, by id: whether each is on and how far its animation is (T08-085).
    pub portals: Vec<(EntityId, bool, f32)>,
    /// The diamond hands of the Kleerofski arena, by id (T09-264).
    pub hands: super::HandLooks,
    /// The state of every effect entity, in the order of the level (T08-089).
    pub effects: Vec<u8>,
    /// T08-095: what scripts switched.
    pub switches: super::switches::SwitchesNet,
    /// What the bodies of the dead still hold, by the dead character (T08-089).
    pub body_tools: Vec<(EntityId, Vec<u32>)>,
    /// The bodies that lie, in the order of the world.
    pub corpses: Vec<Corpse>,
    /// The level's progress.
    pub progress: ProgressNet,
    /// T08-151: what the characters do over what they stand or move with, by id; `None` from a host who does not say.
    pub deeds: Option<Vec<(EntityId, super::replica_deeds::Deed)>>,
    /// T08-174: the full health of the characters whose health a script set; the others' is known from their files.
    pub full_health: Vec<(EntityId, f32)>,
    /// A partial snapshot (T08-051): `puppets`, `items` and `props` list only what the host chose
    /// to send, so what is not listed stays as it is; what is gone is in [`Self::destroyed`].
    pub partial: bool,
    /// The host's ids of puppets and items that no longer exist (partial snapshots only).
    pub destroyed: Vec<EntityId>,
}

impl GameplayWorld {
    #[must_use]
    pub fn spawner_of(&self, id: EntityId) -> EntityId {
        self.spawned_by.get(&id).copied().unwrap_or(EntityId::NULL)
    }

    /// The spawner of `id`; for a rider no spawner made (a ride's rider is made by the ride's own
    /// think), the ride it sits in, or once it has fallen off what the ride came from, so that a
    /// replica can make it too (T08-116).
    fn spawner_or_ride_of(&self, id: EntityId) -> EntityId {
        let spawner = self.spawner_of(id);
        if spawner.is_null() {
            self.ride_of(id)
                .map(|(ride, _)| ride)
                .or_else(|| self.placed_with(id))
                .unwrap_or(EntityId::NULL)
        } else {
            spawner
        }
    }

    /// The dynamic state of this world, for a replica ([`WorldNet`]).
    #[must_use]
    pub fn replica_capture(&self) -> WorldNet {
        let puppets = self
            .puppets
            .iter()
            .map(|(&id, p)| PuppetNet {
                id,
                spawner: self.spawner_or_ride_of(id),
                kind: p.params_path.as_deref().map_or(0, kind_hash),
                position: p.position,
                transform: p.model_transform,
                health: p.health,
                alive: p.alive,
                hidden: p.hidden,
                intent: p.anim,
                locomotion: p.locomotion.clone(),
                burning: (self.replica_burning.iter())
                    .find(|(host, _)| self.replica_resolve(host.to_u64()) == Some(id))
                    .map_or(0, |(_, &f)| f + 1),
                looks_at: self
                    .looked_at_slot(p)
                    .and_then(|slot| u8::try_from(slot).ok())
                    .filter(|slot| *slot <= MAX_LOOK_SLOT)
                    .map_or(0, |slot| slot + 1),
                tools: self.tools_net(p),
                gun: (p.gun.pitch * 1000.0).round() as i16,
                boss: p.script.boss,
                urgent: p.script.boss
                    || p.ai.phase == crate::ai::AiPhase::Attack
                    || matches!(
                        p.anim,
                        AnimIntent::AttackMelee
                            | AnimIntent::AttackShoot
                            | AnimIntent::Scripted
                            | AnimIntent::KnockedOut
                    ),
            })
            .collect();
        let items = self
            .items
            .iter()
            .map(|(&id, i)| BodyNet {
                id,
                // A pick lets the spawner go, but an item that stays for the others is still its copy (T08-116).
                spawner: Some(self.spawner_of(id))
                    .filter(|s| !s.is_null())
                    .unwrap_or(i.made_by),
                position: i.position,
                transform: i.model_transform,
                destroyed: false,
                made_as: i.made_as.clone(),
                taken: i.taken,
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
                made_as: None,
                // T08-071: for a prop, whether a player holds it (bit 0); T08-079: how many
                // times it has turned into a substitute model (the other bits).
                taken: u8::from(p.carried) | (p.substituted.min(127) << 1),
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
            portals: self.flow.portals.net(),
            hands: self.diamond_looks(),
            effects: self.effects_net(),
            switches: self.switches_net(),
            body_tools: self.body_tools_net(),
            deeds: Some(self.deeds_now()),
            full_health: self.full_health_now(),
            // What carries a body at rest is the host's business (T09-860), and a model of its own is known here
            // by the puppet it was (T09-886).
            corpses: self
                .corpses
                .iter()
                .map(|c| Corpse {
                    rest: None,
                    params_path: c.params_path.as_deref().map(|p| params_file(p).to_owned()),
                    ..c.clone()
                })
                .collect(),
            progress: ProgressNet {
                chapter: self.chapters.current.unwrap_or(EntityId::NULL),
                level_exit: self.chapters.level_exit.clone(),
                counter: self.counter,
                timer: self.timer.map(|left| (left, self.timer_total)),
            },
            partial: false,
            destroyed: Vec::new(),
        }
    }

    /// T08-118, for tools: why a replica could or could not make the spawnee `host` (of `spawner`, with the parameter
    /// file `params`) of the host, in a line.
    #[must_use]
    pub fn replica_diag(&self, host: EntityId, spawner: EntityId, params: Option<&str>) -> String {
        let kind = params.map_or(0, kind_hash);
        let tied = self.replica_ids.get(&host.to_u64());
        let Some(setup) = self.spawner_setups.get(&spawner) else {
            return format!(
                "tied {tied:?}; spawner {} not known here (made ones {}, resolves {:?})",
                spawner.to_u64(),
                self.replica_ids.len(),
                self.replica_resolve(spawner.to_u64())
            );
        };
        let multi = setup
            .extras
            .multi
            .as_ref()
            .filter(|m| !m.templates.is_empty());
        let kinds: Vec<u32> = multi.map_or_else(
            || vec![template_kind(&setup.template)],
            |m| m.templates.iter().map(|(r, _)| template_kind(r)).collect(),
        );
        format!(
            "tied {tied:?}; spawner {} known, multi {}, template kinds {kinds:?}, host kind {kind}, unmade says {}",
            spawner.to_u64(),
            multi.is_some(),
            self.replica_unmade
                .iter()
                .any(|(s, k)| *s == spawner.to_u64() && *k == kind)
        )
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
        if self.replica_ids.len() >= MAX_REPLICA_MADE {
            return None;
        }
        let Some(setup) = self.spawner_setups.get(&spawner) else {
            // T08-116: no spawner: the host's own think seated it in a ride (`spawner` is that ride).
            let ride = self.replica_resolve(spawner.to_u64())?;
            let local = self.replica_make_rider(ride, kind, position)?;
            self.replica_tie(host.to_u64(), local);
            return Some(local);
        };
        let template = match setup
            .extras
            .multi
            .as_ref()
            .filter(|m| !m.templates.is_empty())
        {
            // A multi-spawner's own record is no template: its spawnee is one of the templates it
            // lists, the one whose parameter file the host's puppet reports. The file is read as
            // the host's puppet reads it (a level's records name it as a file, ours as text; the
            // path is the record's own on both sides, so it is hashed as it stands). Several
            // templates of one file are the same kind to the replica: the first stands for all.
            Some(multi) => multi
                .templates
                .iter()
                .map(|(r, _)| r)
                .find(|r| template_kind(r) == kind)
                .cloned(),
            None => Some(std::sync::Arc::clone(&setup.template)),
        };
        if template.as_ref().is_none_or(|t| template_kind(t) != kind) {
            // T08-116: a rider that has fallen off is no spawnee: the spawner made its ride.
            let ride = match setup
                .extras
                .multi
                .as_ref()
                .filter(|m| !m.templates.is_empty())
            {
                Some(multi) => multi
                    .templates
                    .iter()
                    .map(|(r, _)| r)
                    .find(|r| self.has_rider_of(r, kind))
                    .cloned(),
                None => Some(std::sync::Arc::clone(&setup.template)),
            };
            if let Some(ride) = ride
                && let Some(local) = self.replica_make_fallen_rider(&ride, kind, position)
            {
                self.replica_tie(host.to_u64(), local);
                return Some(local);
            }
        }
        let Some(template) = template else {
            // The snapshot lists the entity again, so this is tried again at every snapshot: say
            // so once per spawner and kind, not at every one.
            if self.replica_unmade.len() < MAX_UNMADE_TOLD
                && self.replica_unmade.insert((spawner.to_u64(), kind))
            {
                tracing::warn!(
                    spawner = spawner.to_u64(),
                    kind,
                    "T08-110: no template of the spawner has the kind of the host's spawnee; it is not made"
                );
            }
            return None;
        };
        let (_, rotation, _) = transform.to_scale_rotation_translation();
        let local = self.spawn_copy(&template, position, rotation.to_array())?;
        self.spawned_by.insert(local, spawner);
        self.replica_tie(host.to_u64(), local);
        Some(local)
    }

    /// Makes this world look like `net` (a [`replica_capture`](Self::replica_capture) of the
    /// host's); what is no longer in it goes, what is new is made. Returns how many entities it
    /// could not place.
    pub fn replica_apply(&mut self, net: &WorldNet) -> usize {
        // T08-037: what applying a snapshot makes audible or visible on its own (a break that
        // catches up) is not played: only the host's events are.
        let quiet = self.replica_quiet_mark();
        let mut missed = 0;
        missed += self.replica_apply_puppets(&net.puppets, net.partial, &net.destroyed);
        missed += self.replica_apply_items(&net.items, net.partial, &net.destroyed);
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
        self.flow.portals.apply(&net.portals);
        self.apply_diamond_looks(&net.hands);
        self.effects_follow(&net.effects);
        self.switches_follow(&net.switches);
        self.body_tools_follow(&net.body_tools);
        if let Some(deeds) = &net.deeds {
            self.deeds_follow(deeds);
        }
        self.full_health_follows(&net.full_health);
        self.replica_waiting_clips();
        self.corpses.clone_from(&net.corpses);
        for corpse in &mut self.corpses {
            if let Some(own) = self.replica_own_models.get(&corpse.entity) {
                corpse.params_path = Some(own.clone());
            }
        }
        self.chapters.current = (!net.progress.chapter.is_null()).then_some(net.progress.chapter);
        self.chapters
            .level_exit
            .clone_from(&net.progress.level_exit);
        self.counter = net.progress.counter;
        self.timer = net.progress.timer.map(|(left, _)| left);
        self.timer_total = net.progress.timer.map_or(0.0, |(_, total)| total);
        self.replica_quiet(quiet);
        missed
    }

    fn replica_quiet_mark(&self) -> QuietMark {
        QuietMark {
            sounds: self.sounds.pending(),
            breaks: self.model_breaks.len(),
            bursts: self.death_bursts.len(),
            sinks: self.corpse_sinks.len(),
            flung: self.tools.flung.len(),
        }
    }

    fn replica_quiet(&mut self, mark: QuietMark) {
        self.sounds.truncate(mark.sounds);
        self.model_breaks.truncate(mark.breaks);
        self.death_bursts.truncate(mark.bursts);
        self.corpse_sinks.truncate(mark.sinks);
        self.tools.flung.truncate(mark.flung);
    }

    /// Marks this world a co-op replica (T08-037): breaks spawn nothing of their own.
    pub fn set_replica_mode(&mut self, on: bool) {
        self.replica_mode = on;
    }

    /// The entity here that stands for the host's `host` (as 64 bits); the same id for what the
    /// level placed.
    #[must_use]
    pub fn replica_local_id(&self, host: u64) -> EntityId {
        self.replica_resolve(host).unwrap_or(EntityId::NULL)
    }

    /// The local entity of the host's `host`, when there is one: the one made for it, or, for what the level placed, the
    /// same id. A host id that nothing here was made for is **not** its own number here: a replica numbers what it
    /// makes by itself, so that number may well be another entity's (T08-116).
    pub(super) fn replica_resolve(&self, host: u64) -> Option<EntityId> {
        if let Some(&local) = self.replica_ids.get(&host) {
            return Some(local);
        }
        let same = EntityId::from_u64(host);
        (!self.replica_made.contains(&same)).then_some(same)
    }

    /// Whether `local` was made here for an entity of the host's, and not placed by the level.
    pub(super) fn replica_made_here(&self, local: EntityId) -> bool {
        self.replica_made.contains(&local)
    }

    /// `local` was made here for the host's entity `host`.
    fn replica_tie(&mut self, host: u64, local: EntityId) {
        self.replica_ids.insert(host, local);
        self.replica_made.insert(local);
    }

    /// The entities `gone` are no more.
    fn replica_untie(&mut self, gone: &[EntityId]) {
        self.replica_ids.retain(|_, local| !gone.contains(local));
        for id in gone {
            self.replica_made.remove(id);
        }
    }

    /// Seat a player of a replica (`None`: he sits nowhere) as the host says (T08-091).
    pub(crate) fn replica_seat(&mut self, player: EntityId, seat: Option<(EntityId, usize)>) {
        self.rides.set_player(player, seat);
    }

    /// The shots the host says `ride` has left for each fire key (T08-091).
    pub(crate) fn replica_ride_ammo(&mut self, ride: EntityId, left: [Option<i64>; 2]) {
        if let Some(puppet) = self.puppets.get_mut(&ride) {
            for (slot, left) in puppet.script.ammo.iter_mut().zip(left) {
                *slot = left;
            }
        }
    }

    /// Copy the sounds and lines for the co-op clients while `on` (T08-037); zero cost off.
    pub fn net_tap(&mut self, on: bool) {
        self.sounds.set_tap(on);
        match (on, self.tap_messages.is_some()) {
            (true, false) => self.tap_messages = Some(Vec::new()),
            (false, true) => self.tap_messages = None,
            _ => {}
        }
        match (on, self.tap_statics.is_some()) {
            (true, false) => self.tap_statics = Some(Vec::new()),
            (false, true) => self.tap_statics = None,
            _ => {}
        }
        match (on, self.tap_effects.is_some()) {
            (true, false) => self.tap_effects = Some(Vec::new()),
            (false, true) => self.tap_effects = None,
            _ => {}
        }
    }

    /// The seat the sounds made from now on belong to.
    pub fn net_tap_slot(&mut self, slot: u8) {
        self.sounds.set_tap_slot(slot);
    }

    /// What was copied since the last call: sounds with their seat, puppets' voices, script lines.
    pub fn net_tap_take(&mut self) -> NetTapped {
        let (sounds, voices) = self.sounds.take_tap();
        NetTapped {
            sounds,
            voices,
            messages: self
                .tap_messages
                .as_mut()
                .map(std::mem::take)
                .unwrap_or_default(),
            effects: self
                .tap_effects
                .as_mut()
                .map(std::mem::take)
                .unwrap_or_default(),
            statics: self
                .tap_statics
                .as_mut()
                .map(std::mem::take)
                .unwrap_or_default(),
        }
    }

    /// Every puppet's health and whether it lives, by id (what a co-op host watches for hits).
    pub fn net_puppet_states(&self) -> impl Iterator<Item = (EntityId, f32, bool)> + '_ {
        self.puppets.iter().map(|(&id, p)| (id, p.health, p.alive))
    }

    /// A host's sound, heard here (T08-037).
    pub fn inject_world_sound(&mut self, event: crate::world_sounds::WorldSound) {
        self.sounds.push(event);
    }

    /// A host's puppet voice, heard here (T08-037).
    pub fn inject_voice(&mut self, request: crate::action_run::SoundRequest) {
        self.sounds.push_death(request);
    }

    /// What the model of the host's puppet `host` is found by, when it has one of its own (T09-886): what the host
    /// says of a puppet names its parameter file alone.
    pub(crate) fn replica_own_model(&self, host: u64) -> Option<String> {
        self.replica_own_models
            .get(&EntityId::from_u64(host))
            .cloned()
    }

    /// A host's script line, shown here (T08-037).
    pub fn inject_message(&mut self, mut message: super::ScriptMessage) {
        // The host's character is this machine's own one here.
        message.puppet = message
            .puppet
            .map(|host| self.replica_local_id(host.to_u64()));
        self.flow_push_message(message);
    }

    fn replica_apply_puppets(
        &mut self,
        puppets: &[PuppetNet],
        partial: bool,
        destroyed: &[EntityId],
    ) -> usize {
        let mut missed = 0;
        let mut seen = BTreeSet::new();
        for n in puppets {
            // T08-152: an id that is tied to a copy that is no longer here (whatever took it) is untied, so that the
            // record that names it makes it again from the spawner's template, instead of being skipped for good.
            if let Some(&tied) = self.replica_ids.get(&n.id.to_u64())
                && !self.puppets.contains_key(&tied)
            {
                tracing::warn!(
                    host = n.id.to_u64(),
                    spawner = n.spawner.to_u64(),
                    kind = n.kind,
                    "T08-152: the local copy of a host puppet was gone; it is made again"
                );
                self.replica_untie(&[tied]);
            }
            let Some(local) =
                self.replica_find_or_make(n.id, n.spawner, n.kind, n.position, &n.transform)
            else {
                missed += 1;
                self.replica_say_missed(n, false);
                continue;
            };
            let Some(p) = self.puppets.get_mut(&local) else {
                missed += 1;
                self.replica_say_missed(n, true);
                continue;
            };
            self.replica_said_missed.remove(&n.id.to_u64());
            seen.insert(local);
            // T08-152: the draws are made again when the roster changes: a puppet that the host shows or hides, or that
            // lives again here, is a change of it (or an enemy that appears stays without a draw).
            let flips = p.hidden != n.hidden || p.alive != n.alive;
            apply_puppet(p, n);
            if flips {
                self.roster_serial += 1;
            }
            // T08-152: what the host says of its health is what a local hit may not settle.
            if n.alive {
                self.replica_told.insert(local, n.health);
            } else {
                self.replica_told.remove(&local);
            }
            if let Some(own) = &p.own_model_params
                && !self.replica_own_models.contains_key(&n.id)
            {
                self.replica_own_models.insert(n.id, own.clone());
            }
            self.replica_keep_seated(local, n.spawner);
            self.tools_follow(local, &n.tools);
            match n.burning {
                0 => self.replica_burning.remove(&n.id),
                b => self.replica_burning.insert(n.id, b - 1),
            };
            match n.looks_at {
                0 => self.replica_looks.remove(&local),
                slot => self.replica_looks.insert(local, slot - 1),
            };
        }
        let gone: Vec<EntityId> = if partial {
            // T08-051: what is not listed is unchanged; only the named ones are gone.
            destroyed
                .iter()
                .map(|h| self.replica_local_id(h.to_u64()))
                .filter(|id| self.puppets.contains_key(id))
                .collect()
        } else {
            self.puppets
                .keys()
                .filter(|id| !seen.contains(id))
                .copied()
                .collect()
        };
        self.replica_drop_puppets(&gone);
        missed
    }

    /// The puppets `gone` (ids of this world) are no more.
    pub(super) fn replica_drop_puppets(&mut self, gone: &[EntityId]) {
        if gone.is_empty() {
            return;
        }
        for id in gone {
            self.puppets.remove(id);
            self.replica_looks.remove(id);
            self.replica_told.remove(id);
            // T08-112: the host drops this when the death is credited; nothing else would here.
            self.spawned_by.remove(id);
            let _ = self.model.destroy(*id);
        }
        self.roster_serial += 1;
        self.replica_rides_gone(gone);
        self.replica_untie(gone);
    }

    /// T08-152: a record of the host's puppet that this world could not place is said in the log, once for each entity
    /// (until it is placed again): `gone` when it is a copy that was here and is not any more, else one that was never made.
    fn replica_say_missed(&mut self, n: &PuppetNet, gone: bool) {
        const MAX_SAID: usize = 4096;
        if self.replica_said_missed.len() >= MAX_SAID
            || !self.replica_said_missed.insert(n.id.to_u64())
        {
            return;
        }
        let reason = if gone && n.spawner.is_null() {
            "placed by the level, but this world has no such puppet any more"
        } else if gone {
            "its copy is tied here but is gone"
        } else if self.replica_ids.len() >= MAX_REPLICA_MADE {
            "too many copies are made"
        } else if !self.spawner_setups.contains_key(&n.spawner) {
            if self.replica_resolve(n.spawner.to_u64()).is_some() {
                "a rider that could not be seated in its ride"
            } else {
                "its spawner or ride is not known here"
            }
        } else if self
            .replica_unmade
            .iter()
            .any(|(s, k)| *s == n.spawner.to_u64() && *k == n.kind)
        {
            "no template of its spawner has its kind"
        } else {
            "the copy could not be made from the spawner's template"
        };
        tracing::warn!(
            host = n.id.to_u64(),
            spawner = n.spawner.to_u64(),
            kind = n.kind,
            alive = n.alive,
            hidden = n.hidden,
            x = n.position.x,
            y = n.position.y,
            z = n.position.z,
            reason,
            "T08-152: a puppet of the host is not shown here"
        );
    }

    /// T08-152: a copy that a hit of this machine's own brought to zero is not dead here: the host says who dies. It
    /// goes on with the health the host told, and is settled (a body, a cry, a burst, a death spawner) only by the
    /// host's word, which the snapshots bring. What the host has not told of is left to the old rule. Returns how many.
    pub(super) fn replica_undo_local_deaths(&mut self) -> usize {
        if !self.replica_mode {
            return 0;
        }
        let mut undone = 0;
        for (id, p) in &mut self.puppets {
            // T08-156: nor is it knocked down by it.
            p.knocked_down_as_told();
            if p.alive {
                continue;
            }
            let Some(&health) = self.replica_told.get(id) else {
                continue;
            };
            p.alive = true;
            p.health = if health > 0.0 { health } else { 1.0 };
            p.death_noted = false;
            undone += 1;
        }
        if undone > 0 {
            tracing::debug!(
                undone,
                "T08-152: a hit of this machine's own would have killed a copy; the host decides"
            );
        }
        undone
    }

    /// T08-155: the same for what breaks. On a co-op replica a hit of its own asks for no break of a prop or a static
    /// model: the host tells how far each is broken, and only ever further, so one that broke here alone stayed broken
    /// (and gone from the walker's way) while the host's stood. Its death spawner fired here too.
    pub(super) fn replica_drop_local_breaks(&mut self) {
        if !self.replica_mode {
            return;
        }
        self.drop_asked_prop_breaks();
        self.drop_asked_static_breaks();
    }

    fn replica_apply_items(
        &mut self,
        items: &[BodyNet],
        partial: bool,
        destroyed: &[EntityId],
    ) -> usize {
        let mut missed = 0;
        let mut seen = BTreeSet::new();
        let mut changed = false;
        for n in items {
            if n.spawner.is_null()
                && let Some((class, model)) = &n.made_as
                && !self.replica_ids.contains_key(&n.id.to_u64())
                && self.replica_ids.len() < MAX_REPLICA_MADE
            {
                // A thrown tool: nothing placed it and no spawner made it.
                match self.throw_item(class, model.as_deref(), n.position, Vec3::ZERO) {
                    Some(local) => {
                        self.replica_tie(n.id.to_u64(), local);
                    }
                    None => {
                        missed += 1;
                        continue;
                    }
                }
            }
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
            if item.taken != n.taken {
                item.taken = n.taken;
                changed = true;
            }
            if item.position != n.position || item.model_transform != n.transform {
                item.position = n.position;
                item.model_transform = n.transform;
                changed = true;
            }
        }
        let gone: Vec<EntityId> = if partial {
            destroyed
                .iter()
                .map(|h| self.replica_local_id(h.to_u64()))
                .filter(|id| self.items.contains_key(id))
                .collect()
        } else {
            self.items
                .keys()
                .filter(|id| !seen.contains(id))
                .copied()
                .collect()
        };
        if changed {
            self.items_revision += 1;
        }
        self.replica_drop_items(&gone);
        missed
    }

    /// The items `gone` (ids of this world) are no more.
    pub(super) fn replica_drop_items(&mut self, gone: &[EntityId]) {
        if gone.is_empty() {
            return;
        }
        for id in gone {
            self.items.remove(id);
            self.spawned_by.remove(id);
            self.picked_items.insert(*id);
            let _ = self.model.destroy(*id);
        }
        self.replica_untie(gone);
        self.items_revision += 1;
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
            // Out of the list, so that its new model's data can be read.
            let Some(mut prop) = self.props.remove(&local) else {
                missed += 1;
                continue;
            };
            prop.held_elsewhere = n.taken & 1 != 0;
            // T08-079: a broken prop shows, and collides as, the host's substitute model.
            let substituted = self.catch_up_substitute(&mut prop, n.taken >> 1);
            if substituted
                || prop.position != n.position
                || prop.model_transform != n.transform
                || prop.destroyed != n.destroyed
            {
                prop.position = n.position;
                // T08-071: the collision goes where the model went.
                prop.follow(n.transform);
                prop.destroyed = n.destroyed;
                changed = true;
            }
            self.props.insert(local, prop);
        }
        if changed {
            self.props_revision += 1;
        }
        missed
    }

    fn replica_apply_scenery(&mut self, breakables: &[(EntityId, u16)]) {
        // T08-155: what a hit of this machine's own asked for must not join the host's break.
        self.replica_drop_local_breaks();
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
    p.knocked_down_as_told();
    p.locomotion.clone_from(&n.locomotion);
    p.gun.pitch = f32::from(n.gun) / 1000.0;
}

impl GameplayWorld {
    /// The puppets the host says burn (T08-077), for the replica's presentation.
    #[must_use]
    pub fn replica_burning_puppets(&self) -> Vec<crate::combat_fx::BurningPuppet> {
        self.replica_burning
            .iter()
            .filter_map(|(host, &flames)| {
                let local = self.replica_resolve(host.to_u64());
                let puppet = local.and_then(|id| self.puppets.get(&id));
                let Some(puppet) = puppet.filter(|p| p.present()) else {
                    return self.burning_body(*host, usize::from(flames));
                };
                Some(crate::combat_fx::BurningPuppet {
                    entity: puppet.entity,
                    params_path: puppet.model_params().map(str::to_owned),
                    transform: puppet.world_from_model(),
                    stretch: puppet.puppet_stretch(),
                    flames: usize::from(flames),
                })
            })
            .collect()
    }

    /// The replica's own cosmetic step between two snapshots: the clips of the puppets go on
    /// playing, so a body does not stand still for the 33 ms to the next snapshot.
    pub fn replica_advance(&mut self, dt: f32) {
        // T09-942: who died burning burns on as a body, and no longer than it lies there.
        let mut burning = std::mem::take(&mut self.replica_burning);
        burning.retain(|host, _| {
            let local = self.replica_resolve(host.to_u64());
            local.is_some_and(|id| self.puppets.contains_key(&id))
                || self.corpses.iter().any(|c| c.entity == *host)
        });
        self.replica_burning = burning;
        for p in self.puppets.values_mut() {
            p.locomotion.advance(dt);
            p.hear_copy(dt);
        }
        self.replica_body_shows(dt);
        // T08-150: the hulls of a character whose hulls follow its bones are where its clips put them, as on the host: the
        // walking player is stopped by them in his predicted step, and the two bodies at two places made every contact a
        // correction.
        self.follow_bones(dt);
        self.deeds_go_on(dt);
        self.step_shakes(dt);
        self.replica_advance_anims(dt);
    }
}

#[cfg(test)]
#[path = "entities_replica_soak_tests.rs"]
mod soak_tests;

#[cfg(test)]
#[path = "entities_own_model_tests.rs"]
mod own_model_tests;
