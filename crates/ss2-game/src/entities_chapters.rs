//! `GameplayWorld`'s chapter chain (`docs/re/chapter-restore.md` sections 3 and 5,
//! `docs/re/mechanism-classes-world-info.md`): which `CChapterInfoEntity` is current, and the
//! `Started`/`Finished`/`Booted` macro events a level's scripts wait on.
//!
//! Almost every campaign level gates its fights on these events: a script's `Main` is
//! `Wait (event(Chapter001.Started))` followed by the spawner commands, and the chapter after it
//! is started by a script (`Action Chapter002.Start()`) or by a detector area that targets the
//! chapter. Without the events, none of those scripts ever passes its first line and the
//! level's spawners all stay idle (`ss2-app --demo-compare` on the shipped `Demo_0001`:
//! 53 script statements over 45 s, 0 of 82 spawners started).
//!
//! What is modelled, all **medium** in the spec:
//!
//! * **The level start** (section 3, steps 18 to 21, with the first chapter the world info names,
//!   `CWorldInfoEntity.2`): after the macro boot, the chapter becomes current and gets
//!   `Started`, then `Booted`. The first chapter has no chapter before it, so no `Finished`.
//! * **Activation** (section 5, `CChapterInfoEntity::OnTrigger` and `Chapter.Start`, which in
//!   the retail game is the same activation): nothing when the chapter is finished or already
//!   current; else `SetCurrentChapter(chapter, 0)`: walk the chain (`CChapterInfoEntity.2`) from
//!   the current chapter to the target, give every chapter passed on the way `Finished`, make the
//!   target current and give it `Started`. A target that is not ahead on the chain changes
//!   nothing (only a reset goes back). A chapter with a next level path asks for the level
//!   change ([`GameplayWorld::activated_level_exit`]).
//!
//! * **The boot rule** (section 3.3, `COnBootIterator`): an entity that carries a chapter link
//!   (`SBaseEntity.1`) to a chapter **before** the one being booted is left shut down, and is
//!   booted later only on demand. A level that starts at a later chapter (a developer start, a
//!   saved chapter, the demo comparison) therefore does not have the earlier chapters' placed
//!   enemies, pickups and detector areas: [`GameplayWorld::set_start_chapter`] and the boot of a
//!   first chapter go through the same rule, and for the first chapter nothing is before it.
//!   Modelled for what a player meets: placed puppets (removed), item pickups (removed) and
//!   detector areas (dead until a script recharges them). Doors, portals and the other classes
//!   that carry a link keep their state.
//!
//! * **A death** (T09-209, [`GameplayWorld::restore_from`]): the player goes back to the current
//!   chapter's placement ([`GameplayWorld::current_chapter_placement`],
//!   `chapter-restore-players.md` section 2.8) and the level to how it was when that chapter
//!   began. **Stand-in:** the original shuts every entity down and boots it again from the level
//!   file, then runs the scripts from the top (section 3); the port keeps a copy of the world made
//!   at the chapter's start ([`crate::play::PlaySession`]), so what was left over from the chapters
//!   before is still there.
//!
//! Not modelled: the world reset itself, the chapter save and the profile bookkeeping of
//! `MarkStarted`, the boot type.

use std::collections::{BTreeMap, BTreeSet};

use ss2_sim::{EntityId, Record, RecordValue, SpawnReport, World};

use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::DynamicCollider;

use super::level_flow::{StaticSoundCommand, StaticSoundMode};
use super::{GameplayWorld, MemberKey, TRIGGER_TICK_HZ};
use crate::chapter_start::ChapterStart;
use crate::items::ItemEffect;
use crate::triggers::GameEvent;

/// Most links followed along a chapter chain (`SetCurrentChapter`'s own guard against a loop).
const MAX_CHAIN_STEPS: usize = 1_000;

/// Where a player stands at a chapter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChapterPlacement {
    /// The chapter's own position.
    pub position: Vec3,
    /// Its heading, radians about +Y, 0 looking down -Z.
    pub yaw: f32,
    /// `en_bAutoFallDown`: the player is put on the ground under the position.
    pub fall_down: bool,
}

/// The level's chapter chain and which chapter is current.
#[derive(Clone, Debug, Default)]
pub(super) struct Chapters {
    /// Every `CChapterInfoEntity` of the level.
    all: BTreeSet<EntityId>,
    /// `CWorldInfoEntity.2`: the chapter a level start boots.
    first: Option<EntityId>,
    /// The chapter a custom start boots instead ([`GameplayWorld::set_start_chapter`]).
    start: Option<EntityId>,
    /// `CChapterInfoEntity.2` of every chapter that names a next one.
    next: BTreeMap<EntityId, EntityId>,
    /// `en_strNextLevel` of the chapters that have one.
    next_level: BTreeMap<EntityId, String>,
    /// `en_henCurrentChapter`.
    current: Option<EntityId>,
    /// What each chapter gives a player who starts the level at it.
    starts: BTreeMap<EntityId, ChapterStart>,
    /// `en_bFinished` of each chapter.
    finished: BTreeSet<EntityId>,
    /// The next level path of the last activated chapter that has one.
    level_exit: Option<String>,
    /// `SBaseEntity.1` of every placed entity that names a chapter.
    linked: BTreeMap<EntityId, EntityId>,
    /// How many entities the boot rule left shut down.
    shut_down: usize,
    /// The chapters with `en_bAutoFallDown` off.
    no_fall_down: BTreeSet<EntityId>,
}

impl Chapters {
    /// Whether `id` is one of the level's chapters.
    pub(super) fn contains(&self, id: EntityId) -> bool {
        self.all.contains(&id)
    }
}

/// The entity a record reference member points at, if the record and its entity exist.
fn linked(
    record: &Record,
    key: &MemberKey,
    entity_of: &BTreeMap<u32, EntityId>,
) -> Option<EntityId> {
    match record.find(key) {
        Some(RecordValue::Ref(Some(oid))) => entity_of.get(oid).copied(),
        _ => None,
    }
}

impl GameplayWorld {
    /// Read the chapter chain from the records just spawned (`report` maps each record to its
    /// entity). Called by [`Self::spawn_records`]; records with no world info or chapter change
    /// nothing.
    pub(super) fn collect_chapters(&mut self, records: &[Record], report: &SpawnReport) {
        let entity_of: BTreeMap<u32, EntityId> = report
            .entities
            .iter()
            .filter_map(|&(oid, e)| Some((oid, e?)))
            .collect();
        let chapter_class = self.classes.player_start;
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            if let Some(chapter) = linked(record, &MemberKey::named("SBaseEntity", "1"), &entity_of)
            {
                self.chapters.linked.insert(id, chapter);
            }
            if record.class == "CWorldInfoEntity" {
                if let Some(first) = linked(
                    record,
                    &MemberKey::named("CWorldInfoEntity", "2"),
                    &entity_of,
                ) {
                    self.chapters.first = Some(first);
                }
                continue;
            }
            let is_chapter = self
                .model
                .world()
                .class_of(id)
                .is_ok_and(|c| self.model.world().registry().is_a(c, chapter_class));
            if !is_chapter {
                continue;
            }
            self.chapters.all.insert(id);
            self.chapters.starts.insert(id, ChapterStart::read(record));
            let fall = record.find(&MemberKey::named("CChapterInfoEntity", "en_bAutoFallDown"));
            if matches!(fall, Some(RecordValue::Int(0))) {
                self.chapters.no_fall_down.insert(id);
            }
            if let Some(next) = linked(
                record,
                &MemberKey::named("CChapterInfoEntity", "2"),
                &entity_of,
            ) {
                self.chapters.next.insert(id, next);
            }
            if let Some(path) = self.property_text(id, "next_level") {
                self.chapters.next_level.insert(id, path);
            }
        }
    }

    /// The level start's chapter boot (module docs): the chapter to start (the first, or the one
    /// [`Self::set_start_chapter`] chose) becomes current; every chapter before it on the chain
    /// gets `Finished` (`SetCurrentChapter` from the first chapter, section 3 step 19), it gets
    /// `Started`, then `Booted`. Called once, right after the macro boot.
    pub(super) fn start_first_chapter(&mut self) {
        self.boot_music();
        let Some(target) = self.chapters.start.or(self.chapters.first) else {
            return;
        };
        self.shut_down_before(target);
        for chapter in self.chapter_chain() {
            if chapter == target {
                break;
            }
            self.chapters.finished.insert(chapter);
            self.send_chapter_event("Finished", chapter);
        }
        self.chapters.current = Some(target);
        self.chapters.finished.remove(&target);
        self.send_chapter_event("Started", target);
        self.send_chapter_event("Booted", target);
    }

    /// Start the level at `chapter` instead of its first chapter (`PrepareChapterToStart` with a
    /// start chapter name, `chapter-restore.md` section 2.3: the developer's or a custom start).
    /// Only before the scripts boot (the first [`Self::think_triggers`]) and only for a chapter
    /// on the level's chain; returns whether it was taken. The entities of the chapters before it
    /// stay shut down at the boot (module docs: the boot rule).
    pub fn set_start_chapter(&mut self, chapter: EntityId) -> bool {
        if self.macros.booted() || !self.chapter_chain().contains(&chapter) {
            return false;
        }
        self.chapters.start = Some(chapter);
        true
    }

    /// What the chapter the level starts at (the first, or [`Self::set_start_chapter`]'s) gives
    /// the player; `None` for a level without a chapter chain.
    #[must_use]
    pub fn chapter_start(&self) -> Option<&ChapterStart> {
        let id = self.chapters.start.or(self.chapters.first)?;
        self.chapters.starts.get(&id)
    }

    /// What the chapter the player is in gives: the current one, and before the scripts boot the
    /// one the level starts at. `None` for a level without a chapter chain.
    #[must_use]
    pub fn current_chapter_start(&self) -> Option<&ChapterStart> {
        match self.chapters.current {
            Some(id) => self.chapters.starts.get(&id),
            None => self.chapter_start(),
        }
    }

    /// A bit per weapon that the chapters before the current one add, counted from the last of
    /// them that takes the weapons away (`AddWeaponsFromPastChapters`).
    #[must_use]
    pub fn earlier_chapter_weapons(&self) -> u32 {
        let current = self.chapters.current;
        self.chapter_chain()
            .into_iter()
            .take_while(|&c| current.is_some_and(|now| c != now))
            .filter_map(|c| self.chapters.starts.get(&c))
            .fold(0, |bits, chapter| {
                let kept = if chapter.lose_weapons { 0 } else { bits };
                kept | chapter.weapons
            })
    }

    /// A chapter's world position (where a player starts it), if `id` is one of the level's
    /// chapters.
    #[must_use]
    pub fn chapter_position(&self, id: EntityId) -> Option<ss2_core::math::Vec3> {
        if !self.chapters.contains(id) {
            return None;
        }
        let t = self.model.world_transform(id).ok()?;
        Some(ss2_core::math::Vec3::from_array(t.translation))
    }

    /// Where a player of the current chapter starts it; `None` before the scripts boot and for
    /// a level without a chapter chain.
    #[must_use]
    pub fn current_chapter_placement(&self) -> Option<ChapterPlacement> {
        let id = self.chapters.current?;
        let t = self.model.world_transform(id).ok()?;
        let [x, y, z, w] = t.rotation;
        let forward = Quat::from_xyzw(x, y, z, w).normalize() * Vec3::NEG_Z;
        let position = Vec3::from_array(t.translation);
        // Looking straight up or down has heading 0, as the level's own start does.
        let yaw = if forward.x.abs() < 1e-6 && forward.z.abs() < 1e-6 {
            0.0
        } else {
            (-forward.x).atan2(-forward.z)
        };
        (position.is_finite() && yaw.is_finite()).then(|| ChapterPlacement {
            position,
            yaw,
            fall_down: !self.chapters.no_fall_down.contains(&id),
        })
    }

    /// Go back to `saved`, an earlier copy of this world (module docs: a death). What the
    /// presentation told this world since is kept, what was waiting to be drawn or heard is
    /// dropped, and every counter a renderer watches goes on, so that all is drawn anew. The
    /// sounds scripts command are told what they were doing in `saved`.
    pub(crate) fn restore_from(&mut self, saved: &Self) {
        let mut next = saved.clone();
        next.door_collision = self.door_collision;
        next.door_collider_half_extents = std::mem::take(&mut self.door_collider_half_extents);
        next.door_resolved = std::mem::take(&mut self.door_resolved);
        next.event_log = self.event_log.take();
        next.roster_serial = self.roster_serial + 1;
        next.items_revision = self.items_revision + 1;
        next.props_revision = self.props_revision + 1;
        next.scenery.set_revision(self.scenery_revision() + 1);
        next.keep_secrets_of(self);
        // A treasure or an extra life that lay in the level and was taken since stays taken
        // (`chapter-restore.md` section 3.3); what a spawner made comes with its spawner.
        for &id in &self.picked_items {
            let kept = next.items.get(&id).is_some_and(|i| {
                matches!(i.effect, ItemEffect::Treasure { .. } | ItemEffect::Life)
            }) && !next.spawned_by.contains_key(&id);
            if kept {
                next.items.remove(&id);
                next.picked_items.insert(id);
                let _ = next.model.destroy(id);
            }
        }
        next.model.flush_destroyed();
        next.sounds = Default::default();
        next.effect_events.clear();
        next.death_bursts.clear();
        next.model_breaks.clear();
        next.take_script_messages();
        next.take_static_sound_commands();
        // Scripts cannot command a sound that starts by itself; every other one is told again
        // what it was doing, so one started since falls silent.
        let sounds: Vec<EntityId> = next
            .static_sounds()
            .iter()
            .filter(|s| !s.autoplay)
            .map(|s| s.entity)
            .collect();
        for entity in sounds {
            let looping = next.static_sound_mode(entity) == Some(StaticSoundMode::Looping);
            next.push_static_sound(if looping {
                StaticSoundCommand::PlayLooping(entity)
            } else {
                StaticSoundCommand::Stop(entity)
            });
        }
        *self = next;
    }

    /// What a player put on the ground can stand on besides the static world: every moving
    /// collider but the characters'.
    pub(crate) fn standing_colliders(&self) -> Vec<DynamicCollider> {
        let characters: BTreeSet<_> = self.puppets.values().map(|p| p.collider_id).collect();
        let mut colliders = self.colliders();
        colliders.retain(|c| !characters.contains(&c.id));
        colliders
    }

    /// `CChapterInfoEntity::OnTrigger` / `Chapter.Start` (module docs). Returns whether the
    /// current chapter changed.
    pub(crate) fn activate_chapter(&mut self, target: EntityId) -> bool {
        if self.chapters.finished.contains(&target) || self.chapters.current == Some(target) {
            return false;
        }
        let start = self.chapters.current.unwrap_or(target);
        // The chapters from `start` up to (not including) the target, if the target is ahead.
        let mut passed = Vec::new();
        let mut at = start;
        let mut found = false;
        for _ in 0..MAX_CHAIN_STEPS {
            if at == target {
                found = true;
                break;
            }
            passed.push(at);
            match self.chapters.next.get(&at) {
                Some(&n) => at = n,
                None => break,
            }
        }
        if !found {
            tracing::debug!(
                chapter = ?target,
                "a chapter that is not ahead on the chain can't be started"
            );
            return false;
        }
        for chapter in passed {
            self.chapters.finished.insert(chapter);
            self.send_chapter_event("Finished", chapter);
        }
        self.chapters.current = Some(target);
        self.send_chapter_event("Started", target);
        if let Some(path) = self.chapters.next_level.get(&target) {
            self.chapters.level_exit = Some(path.clone());
        }
        true
    }

    /// The boot rule (module docs): shut down every placed entity whose chapter link points at a
    /// chapter before `target` on the chain. A chapter that is not on the chain is not before
    /// anything (`IsChapterBefore` gives no for it), so its entities boot as usual.
    fn shut_down_before(&mut self, target: EntityId) {
        let chain = self.chapter_chain();
        let Some(cut) = chain.iter().position(|&c| c == target) else {
            return;
        };
        let earlier: BTreeSet<EntityId> = chain[..cut].iter().copied().collect();
        if earlier.is_empty() {
            return;
        }
        let shut: Vec<EntityId> = self
            .chapters
            .linked
            .iter()
            .filter(|&(entity, chapter)| earlier.contains(chapter) && !earlier.contains(entity))
            .map(|(&entity, _)| entity)
            .collect();
        let mut puppets_gone = false;
        for entity in shut {
            if self.puppets.remove(&entity).is_some() {
                let _ = self.model.destroy(entity);
                puppets_gone = true;
            } else if self.items.remove(&entity).is_none() && !self.triggers.deactivate(entity) {
                continue;
            }
            self.chapters.shut_down += 1;
        }
        if puppets_gone {
            self.model.flush_destroyed();
            self.roster_serial += 1;
        }
    }

    /// How many placed puppets, pickups and detector areas the boot rule left shut down
    /// ([`Self::set_start_chapter`]; module docs).
    #[must_use]
    pub fn chapter_shut_down_count(&self) -> usize {
        self.chapters.shut_down
    }

    fn send_chapter_event(&mut self, name: &str, chapter: EntityId) {
        self.triggers.send_after(
            GameEvent::Named {
                name: name.to_string(),
                object: Some(chapter),
            },
            0.0,
            TRIGGER_TICK_HZ,
        );
    }

    /// The current chapter (`en_henCurrentChapter`): the first chapter once the scripts have
    /// booted, then whichever a script or a detector area started last.
    #[must_use]
    pub fn current_chapter(&self) -> Option<EntityId> {
        self.chapters.current
    }

    /// The level's chapters in chain order, from the first chapter the world info names.
    #[must_use]
    pub fn chapter_chain(&self) -> Vec<EntityId> {
        let mut out = Vec::new();
        let mut at = self.chapters.first;
        while let Some(c) = at {
            if out.contains(&c) || out.len() >= MAX_CHAIN_STEPS {
                break;
            }
            out.push(c);
            at = self.chapters.next.get(&c).copied();
        }
        out
    }

    /// The next level an activated chapter asks for (`CChapterInfoEntity::OnTrigger`: a chapter
    /// with a next level path changes the level when it is activated, as the levels' "Next Level
    /// Link" chapters are), if one was activated.
    #[must_use]
    pub fn activated_level_exit(&self) -> Option<&str> {
        self.chapters.level_exit.as_deref()
    }
}
