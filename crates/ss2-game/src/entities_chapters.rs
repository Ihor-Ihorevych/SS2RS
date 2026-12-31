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
//!   detector areas (dead until a script recharges them). A door does nothing when it is shut
//!   down, so after a reset one of an earlier chapter is as it was left, not as the level file
//!   placed it (T09-242); a portal goes back into the ground whatever its chapter.
//!
//! * **A death** (T09-209, T09-210, [`GameplayWorld::reset_to_chapter`]): the player goes back
//!   to the current chapter's placement ([`GameplayWorld::current_chapter_placement`],
//!   `chapter-restore-players.md` section 2.8) and the level is reset to that chapter as the
//!   original does it (section 3): every entity is shut down and booted again from what the level
//!   file says, so what was made since is gone (spawned enemies, dropped items) and what is placed
//!   is as it was placed (enemies, items, doors, movers, props, breakables, detector areas,
//!   spawners); the boot rule leaves the earlier chapters' entities shut down; the scripts start
//!   from the top, with a fresh state, and hear `Finished` of every chapter before, then the
//!   chapter's `Started` and `Booted`. The world keeps a copy of itself as the level file made it
//!   ([`crate::play::PlaySession`] takes it before the scripts boot), which is "the level file"
//!   such a reset boots from. What survives the reset, as in the original: the secrets found, the
//!   mission objectives and navigation beacons as the chapter began (the chapter save,
//!   [`ChapterSave`]), and after a death the placed treasure and extra lives taken since the
//!   chapter began.
//!
//! Not modelled: the chapter save's profile bookkeeping of `MarkStarted`, the boot types beyond a
//! death and a continue.

use std::collections::{BTreeMap, BTreeSet};

use ss2_sim::{EntityId, Record, RecordValue, SpawnReport, World};

use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::DynamicCollider;

use super::level_flow::{ObjectiveSave, StaticSoundCommand, StaticSoundMode};
use super::{GameplayWorld, MemberKey, TRIGGER_TICK_HZ};
use crate::chapter_start::ChapterStart;
use crate::items::{ItemEffect, effect_for_class};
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

/// What a reset to a chapter takes from the moment the chapter began: the world's part of the
/// chapter save (`chapter-restore-players.md` section 3), made by [`GameplayWorld::chapter_save`]
/// and kept while the chapter is current.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct ChapterSave {
    chapter: EntityId,
    objectives: ObjectiveSave,
    /// The items taken when the chapter began or was last reset.
    picked_before: BTreeSet<EntityId>,
    /// `scs_ceidUnableToResurrect`: the placed treasure and extra lives taken since the chapter
    /// began.
    unable_to_resurrect: BTreeSet<EntityId>,
    /// The secrets found when the chapter began (T09-241: "Restart Chapter" gives them back; a save
    /// from before it has none and a restart then leaves the secrets as they are).
    #[serde(default)]
    secrets: Option<SecretSave>,
}

/// Which secrets were found, as the chapter began.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct SecretSave {
    pub(super) found: std::collections::BTreeMap<EntityId, bool>,
    pub(super) count: u32,
}

/// What a reset to a chapter does besides putting the world back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResetKind {
    /// A death or a fall: the treasure and extra lives taken since the chapter began stay taken.
    Death,
    /// "Continue Playing": the treasure comes back.
    Continue,
    /// "Restart Chapter" of the in-game menu (T09-241): the treasure comes back and so do the
    /// secrets as the chapter began.
    Restart,
}

impl ChapterSave {
    /// The chapter it was made for.
    pub(crate) const fn chapter(&self) -> EntityId {
        self.chapter
    }
}

/// The level's chapter chain and which chapter is current.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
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
    pub(super) current: Option<EntityId>,
    /// What each chapter gives a player who starts the level at it.
    starts: BTreeMap<EntityId, ChapterStart>,
    /// `en_bFinished` of each chapter.
    finished: BTreeSet<EntityId>,
    /// The next level path of the last activated chapter that has one.
    pub(super) level_exit: Option<String>,
    /// `SBaseEntity.1` of every placed entity that names a chapter.
    pub(super) linked: BTreeMap<EntityId, EntityId>,
    /// The weapons of the pickups placed in each chapter, a bit per index (T09-834). Kept apart
    /// from the items, which are gone once taken.
    placed_weapons: BTreeMap<EntityId, u32>,
    /// How many entities the boot rule left shut down.
    shut_down: usize,
    /// The chapters with `en_bAutoFallDown` off.
    no_fall_down: BTreeSet<EntityId>,
    /// `en_strName` of the first chapter.
    first_name: String,
    /// `ep_ctMaxEvilSpawneesAtOnce` of the chapters that have one (six of the retail game's).
    evil_limits: BTreeMap<EntityId, i32>,
}

/// The `ep_ctMaxEvilSpawneesAtOnce` that means "no limit".
const NO_EVIL_LIMIT: i64 = 10_000;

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
        let mut names: BTreeMap<EntityId, &String> = BTreeMap::new();
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            if let Some(chapter) = linked(record, &MemberKey::named("SBaseEntity", "1"), &entity_of)
            {
                self.chapters.linked.insert(id, chapter);
                if let Some(ItemEffect::Weapon { index, .. }) = effect_for_class(&record.class) {
                    *self.chapters.placed_weapons.entry(chapter).or_insert(0) |= 1 << index;
                }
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
            match record.find(&MemberKey::named("CChapterInfoEntity", "6")) {
                Some(&RecordValue::Int(limit)) if limit != NO_EVIL_LIMIT => {
                    let limit = i32::try_from(limit).unwrap_or(i32::MAX);
                    self.chapters.evil_limits.insert(id, limit);
                }
                _ => {}
            }
            if let Some(RecordValue::Text(name)) =
                record.find(&MemberKey::named("CChapterInfoEntity", "7"))
            {
                names.insert(id, name);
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
        if let Some(name) = self.chapters.first.and_then(|first| names.get(&first)) {
            self.chapters.first_name = (*name).clone();
        }
    }

    /// The name of the level's first chapter; empty without one.
    pub(crate) fn first_chapter_name(&self) -> &str {
        &self.chapters.first_name
    }

    /// The current chapter's own limit of evil spawnees at once, if it has one.
    pub(super) fn current_chapter_evil_limit(&self) -> Option<i32> {
        let current = self.chapters.current?;
        self.chapters.evil_limits.get(&current).copied()
    }

    /// The level start's chapter boot (module docs): the chapter to start (the first, or the one
    /// [`Self::set_start_chapter`] chose) becomes current; every chapter before it on the chain
    /// gets `Finished` (`SetCurrentChapter` from the first chapter, section 3 step 19), it gets
    /// `Started`, then `Booted`. Called once, right after the macro boot.
    pub(super) fn start_first_chapter(&mut self) {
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

    /// A bit per weapon that any chapter of the level adds to the players (T08-112): what the presentation reads before
    /// play so that a chapter that starts later does not read it in its first frame.
    #[must_use]
    pub fn all_chapter_weapons(&self) -> u32 {
        self.chapters
            .starts
            .values()
            .fold(0, |bits, c| bits | c.weapons)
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
    /// them that takes the weapons away, and per weapon pickup placed in those chapters; no
    /// pickup counts when the current chapter takes the weapons away
    /// (`AddWeaponsFromPastChapters`).
    #[must_use]
    pub fn earlier_chapter_weapons(&self) -> u32 {
        // Before the scripts boot, the chapter the level was asked to start at.
        let current = self.chapters.current.or(self.chapters.start);
        let loses = current
            .and_then(|c| self.chapters.starts.get(&c))
            .is_some_and(|c| c.lose_weapons);
        self.chapter_chain()
            .into_iter()
            .take_while(|&c| current.is_some_and(|now| c != now))
            .filter_map(|c| Some((c, self.chapters.starts.get(&c)?)))
            .fold(0, |bits, (id, chapter)| {
                let kept = if chapter.lose_weapons { 0 } else { bits };
                let placed = self.chapters.placed_weapons.get(&id);
                let placed = placed.filter(|_| !loses).copied().unwrap_or(0);
                kept | chapter.weapons | placed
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

    /// Where a player of the current chapter starts it. Before the scripts boot this is the chapter
    /// that [`Self::set_start_chapter`] chose (T09-779), or `None` if none was: the player then
    /// starts at the level's own start. `None` also for a level without a chapter chain.
    #[must_use]
    pub fn current_chapter_placement(&self) -> Option<ChapterPlacement> {
        self.chapter_placement(self.chapters.current.or(self.chapters.start)?)
    }

    /// Where a player of chapter `id` starts it; `None` if `id` is not one of the level's chapters.
    #[must_use]
    pub(super) fn chapter_placement(&self, id: EntityId) -> Option<ChapterPlacement> {
        if !self.chapters.contains(id) {
            return None;
        }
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

    /// The chapter save of the current chapter (module docs: a death), made as it becomes
    /// current; `None` before the scripts boot and for a level without a chapter chain.
    #[must_use]
    pub(crate) fn chapter_save(&self) -> Option<ChapterSave> {
        Some(ChapterSave {
            chapter: self.chapters.current?,
            objectives: self.objective_save(),
            picked_before: self.picked_items.clone(),
            unable_to_resurrect: BTreeSet::new(),
            secrets: Some(self.secret_save()),
        })
    }

    /// Whether the level's scripts have booted (the first [`Self::think_triggers`]): before that
    /// this world is still as the level file made it.
    #[must_use]
    pub(crate) fn scripts_booted(&self) -> bool {
        self.macros.booted()
    }

    /// The reset to the start of `save`'s chapter (module docs: a death; `chapter-restore.md`
    /// section 3). `level` is this world as the level file made it, before its scripts booted:
    /// everything is taken from it again, the entities of the chapters before are left shut down
    /// and the scripts start from the top, hearing `Finished` of every earlier chapter, then the
    /// chapter's `Started` and `Booted` ([`Self::boot_macros`]). Of the world before the reset only
    /// stays what the original keeps: the secrets found (no boot restores them on a death), the
    /// objectives and beacons as the chapter began (the chapter save), and, when `skip_taken` (a
    /// death), the treasure and extra lives taken since the chapter began
    /// (`scs_ceidUnableToResurrect`, section 3.3). What the presentation told this world (door
    /// models and collision) is kept and every counter a renderer watches goes on, so that all is
    /// drawn anew.
    #[cfg(test)]
    pub(crate) fn reset_to_chapter(
        &mut self,
        level: &Self,
        save: &mut ChapterSave,
        skip_taken: bool,
    ) {
        let kind = if skip_taken {
            ResetKind::Death
        } else {
            ResetKind::Continue
        };
        self.reset_to_chapter_as(level, save, kind);
    }

    /// [`Self::reset_to_chapter`] for a [`ResetKind`].
    pub(crate) fn reset_to_chapter_as(
        &mut self,
        level: &Self,
        save: &mut ChapterSave,
        kind: ResetKind,
    ) {
        let skip_taken = kind == ResetKind::Death;
        let mut next = level.clone();
        if !next.set_start_chapter(save.chapter) {
            tracing::warn!(chapter = ?save.chapter, "the chapter to reset to is not on the level's chain");
        }
        self.carry_into_reset(&mut next);
        self.leave_doors_before(save.chapter, &mut next);
        next.restore_objectives(&save.objectives);
        if kind == ResetKind::Restart {
            // The restart is a fresh start of the chapter: what was taken before stays forgotten.
            save.unable_to_resurrect.clear();
            if let Some(secrets) = &save.secrets {
                next.restore_secrets(secrets);
            }
        }
        // A placed treasure or extra life taken since the chapter began; what a spawner made is not
        // in the level file.
        for &id in self
            .picked_items
            .difference(&save.picked_before)
            .filter(|_| kind != ResetKind::Restart)
        {
            let lasting = next.items.get(&id).is_some_and(|i| {
                matches!(i.effect, ItemEffect::Treasure { .. } | ItemEffect::Life)
            }) && !next.spawned_by.contains_key(&id);
            if lasting {
                save.unable_to_resurrect.insert(id);
            }
        }
        if skip_taken {
            for &id in &save.unable_to_resurrect {
                if next.items.remove(&id).is_some() {
                    let _ = next.model.destroy(id);
                }
                next.picked_items.insert(id);
            }
            next.model.flush_destroyed();
        }
        save.picked_before.clone_from(&next.picked_items);
        self.quiet_reset(&mut next);
        // T09-793: the players are at the chapter's start before its scripts boot, so a script
        // that asks for them at once (`GetAllPlayersInRange` before the first Netricsa message
        // of `5_2` and `5_3`) finds them.
        next.players = self.players.clone();
        let position = next.chapter_position(save.chapter);
        let health = next.current_chapter_start().map(|c| c.health as f32);
        for player in next.players.values_mut() {
            player.alive = true;
            player.position = position.unwrap_or(player.position);
            player.health = health.unwrap_or(player.health);
        }
        *self = next;
        self.boot_macros();
    }

    /// What a world put back from `level` keeps of the one before: the presentation's own state,
    /// the secrets found and the counters a renderer watches (shared by [`Self::reset_to_chapter`]
    /// and [`Self::replica_reset`]).
    fn carry_into_reset(&mut self, next: &mut Self) {
        next.spawn_effective = self.spawn_effective;
        // T09-930: the copy of the level is from before the session said how many play, and the scripts boot at once.
        next.set_single_player(self.is_single_player());
        next.keep_enemy_multiplier_of(self);
        next.keep_effect_starts_of(self);
        // T08-125: whose screen this is, and whose turn: the copy of the level is from before anybody had a seat.
        next.local_slot = self.local_slot;
        next.acting_slot = self.acting_slot;
        next.door_collision = self.door_collision;
        next.door_collider_half_extents = std::mem::take(&mut self.door_collider_half_extents);
        next.door_resolved = std::mem::take(&mut self.door_resolved);
        for (id, door) in &self.doors {
            if let Some(fresh) = next.doors.get_mut(id) {
                fresh.anim_len = door.anim_len;
            }
        }
        self.carry_door_boxes(next);
        next.event_log = self.event_log.take();
        next.roster_serial = self.roster_serial + 1;
        next.items_revision = self.items_revision + 1;
        next.props_revision = self.props_revision + 1;
        next.scenery.set_revision(self.scenery_revision() + 1);
        next.keep_secrets_of(self);
        next.keep_music_channels(self);
        next.enemy_heights = self.enemy_heights;
    }

    /// A door does nothing when it is shut down, and the boot rule does not boot it when its chapter
    /// is before `target`: it stays as it was left, where every other door is as the level file
    /// placed it (T09-242).
    fn leave_doors_before(&self, target: EntityId, next: &mut Self) {
        for entity in self.linked_before(target) {
            if let (Some(left), Some(door)) = (self.doors.get(&entity), next.doors.get_mut(&entity))
            {
                *door = *left;
                door.leave_shut_down();
            }
        }
    }

    /// Empties what the new world would otherwise play of the old one, and shuts down the static
    /// sounds the old one started.
    fn quiet_reset(&self, next: &mut Self) {
        next.sounds = self.sounds.silenced();
        next.effect_events.clear();
        next.death_bursts.clear();
        next.corpse_sinks.clear();
        next.water_fx.clear();
        next.model_breaks.clear();
        next.take_script_messages();
        next.take_static_sound_commands();
        // A static sound is shut down: one a script started falls silent (one that plays by itself
        // was never stopped).
        for setup in self.static_sounds().iter().filter(|s| !s.autoplay) {
            let mode = self.static_sound_mode(setup.entity).unwrap_or_default();
            if mode != StaticSoundMode::Stopped {
                next.push_static_sound(StaticSoundCommand::Stop(setup.entity));
            }
        }
        // T09-855: the copy of the level may be from before a client came; the host goes on making its copies.
        next.net_tap(self.tap_messages.is_some());
    }

    /// T08-057: a co-op replica follows the host's reset to a chapter. The world is made again from
    /// `level` (the replica's own copy as the level file made it), so what the level placed has the
    /// ids the host's has; no script boots here, the host's next whole snapshot says what is left
    /// of it.
    pub(crate) fn replica_reset(&mut self, level: &Self) {
        let mut next = level.clone();
        self.carry_into_reset(&mut next);
        self.quiet_reset(&mut next);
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

    /// The placed entities, chapters aside, whose chapter link points at a chapter before `target`.
    fn linked_before(&self, target: EntityId) -> Vec<EntityId> {
        let chain = self.chapter_chain();
        let Some(cut) = chain.iter().position(|&c| c == target) else {
            return Vec::new();
        };
        let earlier: BTreeSet<EntityId> = chain[..cut].iter().copied().collect();
        self.chapters
            .linked
            .iter()
            .filter(|&(entity, chapter)| earlier.contains(chapter) && !earlier.contains(entity))
            .map(|(&entity, _)| entity)
            .collect()
    }

    /// The boot rule (module docs): shut down every placed entity whose chapter link points at a
    /// chapter before `target` on the chain. A chapter that is not on the chain is not before
    /// anything (`IsChapterBefore` gives no for it), so its entities boot as usual.
    fn shut_down_before(&mut self, target: EntityId) {
        let mut puppets_gone = false;
        for entity in self.linked_before(target) {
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

    /// T08-126: whether `chapter` is the one being played: current and not finished.
    #[must_use]
    pub(crate) fn chapter_is_running(&self, chapter: EntityId) -> bool {
        self.chapters.current == Some(chapter) && !self.chapters.finished.contains(&chapter)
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

    /// T08-154: the host of this replica said that the level is over, with the way on it takes. The snapshot that would
    /// carry it need not come: the host's world stands from that moment.
    pub(crate) fn replica_level_exit(&mut self, path: &str) {
        self.chapters.level_exit = Some(path.to_owned());
    }

    /// Ask for the next level without its trigger (T10-134, the `skip` cheat): the first next level
    /// path along the chapter chain, else of any chapter. `false` when the level has none.
    pub(crate) fn exit_to_next_level(&mut self) -> bool {
        let path = self
            .chapter_chain()
            .iter()
            .find_map(|c| self.chapters.next_level.get(c))
            .or_else(|| self.chapters.next_level.values().next())
            .cloned();
        let found = path.is_some();
        if found {
            self.chapters.level_exit = path;
        }
        found
    }
}
