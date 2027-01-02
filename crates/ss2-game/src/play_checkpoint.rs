//! A death goes back to the start of the current chapter (T09-209, T09-210,
//! `docs/re/chapter-restore.md` and `chapter-restore-players.md`).
//!
//! Before the level's scripts boot the session keeps a copy of the gameplay world as the level
//! file made it. A death with a life left, "Continue Playing" and a fall out of the level reset
//! the world to the current chapter from that copy, as the original does
//! ([`crate::entities::GameplayWorld::reset_to_chapter`]): everything placed is as placed, whatever was made since
//! is gone, the earlier chapters' entities are left out and the scripts start again from the top,
//! with the earlier chapters' `Finished` and the chapter's `Started` and `Booted`. The player
//! stands at the chapter's own placement with the chapter's health and armour; the owner of the
//! inventory takes the weapons from [`PlaySession::boot_inventory`], which works from what
//! [`PlaySession::set_checkpoint_carry`] was told. Lives, score, the time played and the secrets
//! found are not taken back; the mission objectives and beacons, the player's pickups and the
//! kill count go back to how they were when the chapter began, and after a death a treasure or an
//! extra life taken since then stays taken (`chapter-restore.md` section 3.3).
//!
//! A player on foot outside the level's enemy heights is put back over the current chapter's
//! place (T09-794): no death, no life, no reset. Without a chapter it is a fall out of the level,
//! an abyss death that takes a life like any other (T09-573,
//! [`PlaySession::fall_out_of_the_level`]). A killer volume above the lower height comes first,
//! for the dead are not moved.
//!
//! **Stand-ins** (T09-794). The player put back stands still (what the original leaves of his
//! speed was not read), and a player driving keeps the drive's own net under the level.
//!
//! **Stand-ins.** "Continue Playing" has no reset of its own in the original (boot type 4 has no caller): it
//! resets as a death does but brings back the treasure.

use ss2_core::math::Vec3;
use ss2_physics::query::QueryFilter;
use ss2_sim::EntityId;

use super::PlaySession;
use super::save::same_name;
use crate::campaign::PlayerCarry;
use crate::chapter_start::PlayerBoot;
use crate::coop::PlayerSlot;
use crate::entities::{ChapterPlacement, ChapterSave, GameplayWorld, ResetKind};
use crate::flames::Flames;
use crate::items::PlayerPickups;
use crate::player::PlayerVitals;

/// How far above a chapter's placement the search for the ground starts, metres
/// (`chapter-restore-players.md` section 2.8).
const FALL_DOWN_LIFT: f32 = 2.0;

/// How far above the chapter's placement a player out of the level's heights is put, metres.
const PUT_BACK_LIFT: f32 = 0.5;

/// How far down the ground is looked for, metres.
const FALL_DOWN_RANGE: f32 = 1000.0;

/// How the level was when the current chapter began.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Checkpoint {
    save: ChapterSave,
    pickups: PlayerPickups,
    kills: u32,
    /// What the player held, once the owner of the inventory has said.
    pub(super) carry: Option<PlayerCarry>,
    /// What the other players of a co-op game held when the chapter began, by name (T09-835): the original
    /// saves and restores each player's own. Those of players who have left since are kept.
    #[serde(default)]
    pub(super) seat_carry: Vec<(String, PlayerCarry)>,
    /// The chapter has begun and the owner of the inventories has not said what they held.
    #[serde(default)]
    team_pending: bool,
    /// The lives left, whether they are out, and the score when the chapter began (T09-241).
    #[serde(default)]
    lives: Option<(u32, bool)>,
    /// `None` in a save from before it was kept (T09-771): the score is then left as it is.
    #[serde(default)]
    score: Option<i64>,
    /// The playing time when the chapter began (T10-155); `None` in a save of an older build.
    #[serde(default)]
    seconds: Option<f32>,
    /// Each player's own board when the chapter began (T09-855); empty in a save of an older
    /// build.
    #[serde(default)]
    seats: Vec<SeatRecord>,
}

/// What one player of a team had when the chapter began.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SeatRecord {
    slot: u8,
    name: String,
    kills: u32,
    score: i64,
}

/// Of how many players who are gone or here it is kept what they held as the chapter began.
const MAX_SEAT_CARRY: usize = 32;

impl PlaySession {
    /// The playing seconds and the score of the level as its current chapter began (T10-155: the
    /// original's running record); zeroes without a chapter.
    #[must_use]
    pub fn chapter_statistics(&self) -> (u32, i64) {
        self.checkpoint.as_ref().map_or((0, 0), |c| {
            (
                c.seconds.map_or(0, |s| s.max(0.0) as u32),
                c.score.unwrap_or(0),
            )
        })
    }

    /// Whether a chapter has begun whose weapons are not known yet: the owner of the player's
    /// inventory hands them to [`Self::set_checkpoint_carry`]. Not while he lies dead (T09-855):
    /// what he holds then is not what he goes on with, and no game can be saved.
    #[must_use]
    pub fn checkpoint_wants_carry(&self) -> bool {
        self.vitals.is_alive() && self.checkpoint.as_ref().is_some_and(|c| c.carry.is_none())
    }

    /// What the player holds as the current chapter begins: a death gives these weapons back.
    /// Kept only while [`Self::checkpoint_wants_carry`].
    pub fn set_checkpoint_carry(&mut self, carry: PlayerCarry) {
        if let Some(checkpoint) = &mut self.checkpoint {
            checkpoint.carry.get_or_insert(carry);
        }
    }

    /// Whether a chapter has begun for which the other players' inventories are not known yet
    /// ([`Self::set_checkpoint_team`]).
    #[must_use]
    pub fn checkpoint_wants_team(&self) -> bool {
        self.checkpoint.as_ref().is_some_and(|c| c.team_pending)
    }

    /// What the other players hold as the current chapter begins, by name: what a restart gives each of them
    /// back. One not named keeps what was kept of him before.
    pub fn set_checkpoint_team(&mut self, team: Vec<(String, PlayerCarry)>) {
        if let Some(checkpoint) = &mut self.checkpoint
            && std::mem::take(&mut checkpoint.team_pending)
        {
            checkpoint
                .seat_carry
                .retain(|(name, _)| team.iter().all(|(n, _)| !same_name(n, name)));
            checkpoint.seat_carry.extend(team);
        }
    }

    /// A player whose inventory was first made after the chapter began (the first frames of a level, a late
    /// joiner): kept as what he began it with, unless something of his name is kept already.
    pub fn add_checkpoint_seat(&mut self, name: &str, carry: PlayerCarry) {
        let here: Vec<String> = (self.seated().into_iter())
            .filter_map(|slot| self.player_name(slot).map(str::to_owned))
            .collect();
        if let Some(checkpoint) = &mut self.checkpoint
            && (checkpoint.seat_carry.iter()).all(|(n, _)| !same_name(n, name))
        {
            // T08-205: one who comes back under ever new names must not fill it.
            if checkpoint.seat_carry.len() >= MAX_SEAT_CARRY
                && let Some(gone) = (checkpoint.seat_carry.iter())
                    .position(|(n, _)| here.iter().all(|h| !same_name(h, n)))
            {
                checkpoint.seat_carry.remove(gone);
            }
            checkpoint.seat_carry.push((name.to_owned(), carry));
        }
    }

    /// What the player in `slot` held as the chapter began: the local player's own, another's by his name.
    /// `None` for one who was not there.
    pub(super) fn saved_carry(&self, slot: PlayerSlot) -> Option<&PlayerCarry> {
        let checkpoint = self.checkpoint.as_ref()?;
        if slot == self.local_player() {
            return checkpoint.carry.as_ref();
        }
        let name = self.player_name(slot)?;
        checkpoint
            .seat_carry
            .iter()
            .find(|(n, _)| same_name(n, name))
            .map(|(_, carry)| carry)
    }

    /// Whether the level was put back since the last call: whatever is drawn or heard of it is
    /// to be made anew. The app's scope is dropped with it, so the view is unzoomed here.
    pub fn take_restored(&mut self) -> bool {
        if self.restored {
            self.set_sniper_zoom(1.0, 1.0);
        }
        std::mem::take(&mut self.restored)
    }

    /// Keep the world as the level file made it, once, before its scripts boot (the copy every
    /// reset boots from).
    pub(super) fn keep_level_boot(&mut self) {
        if self.level_boot.is_none() && !self.gameplay.scripts_booted() {
            self.level_boot = Some(Box::new(self.gameplay.clone()));
        }
    }

    /// The world as the level file made it (where it put each thing), once the session has gone beyond that: `None`
    /// before the first step of a new game, whose world is still that one.
    #[must_use]
    pub fn level_world(&self) -> Option<&GameplayWorld> {
        self.level_boot.as_deref()
    }

    /// Make the chapter save if a chapter has become current, whether the player lives or lies dead
    /// (T09-950, `chapter-restore.md` section 5: at every chapter start). The chapter that ends the
    /// level is not one to come back to.
    pub(super) fn mark_checkpoint(&mut self) {
        if self.gameplay.activated_level_exit().is_some() {
            return;
        }
        let Some(chapter) = self.gameplay.current_chapter() else {
            return;
        };
        if self
            .checkpoint
            .as_ref()
            .is_some_and(|c| c.save.chapter() == chapter)
        {
            return;
        }
        let Some(save) = self.gameplay.chapter_save() else {
            return;
        };
        let seat_carry = self
            .checkpoint
            .take()
            .map(|c| c.seat_carry)
            .unwrap_or_default();
        let seats = self.seat_records();
        self.checkpoint = Some(Checkpoint {
            seats,
            save,
            pickups: self.pickups.clone(),
            kills: self.kills,
            carry: None,
            seat_carry,
            team_pending: true,
            lives: Some({
                let (left, over) = self.game_mode.lives_state();
                (left, over && self.vitals.is_alive())
            }),
            score: Some(self.game_mode.score()),
            seconds: Some(self.game_mode.frozen_at().unwrap_or(self.play_time)),
        });
        self.coop_note(super::coop_replication::NetEvent::Checkpoint);
    }

    /// Every seated player's board now (T09-855).
    fn seat_records(&self) -> Vec<SeatRecord> {
        self.seated()
            .into_iter()
            .filter_map(|slot| {
                let info = self.seat_info.get(slot.index())?.as_ref()?;
                Some(SeatRecord {
                    slot: slot.0,
                    name: info.name.clone(),
                    kills: info.kills,
                    score: info.score,
                })
            })
            .collect()
    }

    /// What a loaded save kept of players not back yet, after "Restart Chapter" (T09-855): their
    /// lives stay, their board is the chapter start's.
    fn restart_returning(&mut self) {
        let records = self.checkpoint.as_ref().map(|c| c.seats.as_slice());
        let Some(records) = records.filter(|r| !r.is_empty()) else {
            return;
        };
        for saved in &mut self.returning {
            let record = records.iter().find(|r| r.name == saved.name);
            saved.kills = record.map_or(0, |r| r.kills);
            saved.score = record.map_or(0, |r| r.score);
        }
    }

    /// The lives and the board of a team after "Restart Chapter" (T09-855). The player at this
    /// screen gets his lives as the chapter began; a player of another machine keeps those he has
    /// (`chapter-restore-players.md` section 1: boot type 3 on a client sets column B to 0), and
    /// one who had spent them comes back on his last. Kills and score are the chapter start's for
    /// each; one who was not there then has none.
    fn restore_seats(&mut self) {
        let Some(checkpoint) = &self.checkpoint else {
            return;
        };
        let (mine, records) = (checkpoint.lives, checkpoint.seats.clone());
        let (local, active) = (self.local.index(), self.active.index());
        for slot in self.seated() {
            let lives = match mine {
                Some(lives) if slot.index() == local => lives,
                _ => (self.seat_lives(slot).0, false),
            };
            if slot.index() == active {
                self.game_mode.set_lives_state(lives.0, lives.1);
            }
            let Some(info) = self.seat_info[slot.index()].as_mut() else {
                continue;
            };
            info.lives = Some(lives);
            if records.is_empty() {
                continue;
            }
            // The player at this screen may have been renamed since.
            let record = records
                .iter()
                .find(|r| r.slot == slot.0 && (slot.index() == local || r.name == info.name))
                .or_else(|| records.iter().find(|r| r.name == info.name));
            info.kills = record.map_or(0, |r| r.kills);
            info.score = record.map_or(0, |r| r.score);
        }
    }

    /// Reset the level to the current chapter and put the player at its placement; a level
    /// without chapters only puts the player back at its start. `death` says whether the treasure
    /// taken since the chapter began stays taken (a death or a fall, not a continue).
    pub(super) fn return_to_chapter(&mut self, kind: ResetKind) {
        self.return_pending = false;
        self.dying = None;
        self.abyss_fall = None;
        if self.drive.is_some() {
            self.dismount();
        }
        // A level with no chapter to go back to still loses these, in every seat alike.
        self.forget_the_old_world();
        let (Some(level), Some(checkpoint)) =
            (self.level_boot.as_deref(), self.checkpoint.as_mut())
        else {
            self.respawn();
            return;
        };
        self.gameplay
            .reset_to_chapter_as(level, &mut checkpoint.save, kind);
        self.kills = checkpoint.kills;
        // Nothing the player rode or held is left of the world before.
        let _ = self.gameplay.leave_ride(self.me());
        self.gameplay.empty_all_hands();
        let solidity = self.gameplay.static_solidity();
        self.physics.set_static_solid(&solidity);
        // What of the fight is the session's own.
        self.projectiles = Default::default();
        self.fx = Default::default();
        self.fx.set_tap(self.coop_events_on());
        self.flames = Flames::new();
        self.impact_marks = Default::default();
        self.last_explosions.clear();
        self.last_kills.clear();
        self.power_ups = crate::power_ups::PowerUpTimers::new();
        self.throw_wound = None;
        self.fire_taken = self.fire_before;
        self.restored = true;
        // T08-057: clients rebuild their worlds, and get a whole snapshot to do it from.
        self.world_epoch = self.world_epoch.wrapping_add(1);
        self.coop_views_resync_all();
        let chapter = self.gameplay.current_chapter().unwrap_or(EntityId::NULL);
        self.coop_note(super::coop_replication::NetEvent::ChapterRestored {
            chapter: chapter.to_u64(),
        });
        self.respawn();
    }

    /// What the seat at play had of the world before a reset: every seat of a team loses it
    /// alike.
    pub(super) fn forget_the_old_world(&mut self) {
        if let Some(checkpoint) = &self.checkpoint {
            self.pickups = checkpoint.pickups.clone();
        }
        self.grip = Default::default();
        self.saw_shake = Default::default();
        self.grenade.forget_the_wait();
        self.weapon_contacts.clear();
        self.body_terms.clear();
        self.player_hits.clear();
        // T09-855: what a killer of the old world dealt a teammate is not for his new body.
        self.killer_hits.clear();
    }

    /// "Restart Chapter" of the in-game menu (T09-241, boot type 3, `chapter-restore-players.md` row 3):
    /// the world goes back to the current chapter as on a death, but the secrets and the treasure
    /// come back too, and every seated player is rebuilt as the chapter began: health, armour,
    /// ammunition and weapons (the owner of the inventory takes them from [`Self::boot_inventory`]),
    /// lives, score, kills and the playing time. A replica never restarts (the host decides); `false` then, and for a
    /// level without a chapter chain.
    pub fn restart_chapter(&mut self) -> bool {
        if self.is_replica() || self.checkpoint.is_none() || self.level_boot.is_none() {
            return false;
        }
        self.return_to_chapter(ResetKind::Restart);
        // The playing time goes back with the chapter's saved statistics (boot type 3); a death keeps it.
        if let Some(seconds) = self.checkpoint.as_ref().and_then(|c| c.seconds) {
            self.play_time = seconds;
        }
        self.rebuild_player();
        self.restart_returning();
        if self.is_coop() {
            self.restore_seats();
            self.protect_boot();
            for slot in self.seated() {
                if slot != self.active {
                    self.as_player(slot, |s| {
                        s.boot_at_the_start(slot);
                        s.rebuild_player();
                    });
                }
            }
        }
        true
    }

    /// A script's `macResetWorldToCurrentChapter` (T09-772): [`Self::restart_chapter`], with
    /// every player of the team back on his feet where the chapter starts him. `false` when
    /// there is nothing to restart.
    pub(super) fn restart_from_script(&mut self) -> bool {
        if !self.restart_chapter() {
            return false;
        }
        // A death this very update is answered by the restart.
        self.return_pending = false;
        self.respawn_due = false;
        if self.is_coop() {
            self.revive_if_out();
            for slot in self.seated() {
                if slot != self.active {
                    self.as_player(slot, |s| {
                        s.revive_if_out();
                        s.sync_player_record();
                    });
                }
            }
        }
        true
    }

    /// The active player as the chapter's saved player had him: vitals, lives and score.
    fn rebuild_player(&mut self) {
        let coop = self.is_coop();
        let Some(checkpoint) = &self.checkpoint else {
            return;
        };
        let (lives, score) = (checkpoint.lives, checkpoint.score);
        let checkpoint_seconds = checkpoint.seconds;
        // T09-835: each player as he began the chapter; one who was not there as one who joins it.
        let slot = self.active;
        // One who lay dead as the chapter began keeps the chapter's values (T09-855).
        let saved = self
            .saved_carry(slot)
            .filter(|c| c.health > 0)
            .map(|c| (c.health, c.armor));
        let joined = || {
            (slot != self.local_player())
                .then(|| self.join_inventory())
                .flatten()
                .map(|c| (c.health, c.armor))
        };
        if let Some((health, armor)) = saved.or_else(joined) {
            self.vitals = PlayerVitals::spawn(health as f32, armor as f32);
        }
        // A team's players have each their own ([`Self::restore_seats`]).
        if !coop && let Some((left, over)) = lives {
            self.game_mode.set_lives_state(left, over);
        }
        if let Some(score) = score {
            self.game_mode.set_score(score);
        }
        // T09-802: only a level's start counts the statistics again; frozen ones stand at the
        // chapter's time now.
        if let Some(seconds) = checkpoint_seconds {
            self.game_mode.move_frozen(seconds);
        }
        self.boot = Some(PlayerBoot::Restart);
    }

    /// Where a player starts now, feet and heading: the current chapter's placement, or the
    /// level's start before there is one.
    pub(super) fn start_place(&mut self) -> (Vec3, f32) {
        match self.gameplay.current_chapter_placement() {
            Some(place) => (self.on_ground(place), place.yaw),
            None => {
                let start = self.scene.start();
                (start.position, start.yaw)
            }
        }
    }

    /// T09-794: put a living player on foot who has left the level's enemy heights back over the
    /// current chapter's place, facing as it does; without a chapter, or with a position that is
    /// no number, he has fallen out of the level.
    pub(super) fn keep_in_the_level(&mut self) {
        let at = self.walker.position;
        if self.dying.is_some()
            || !self.vitals.is_alive()
            || (at.is_finite() && !self.gameplay.is_out_of_enemy_heights(at.y))
        {
            return;
        }
        match self.gameplay.current_chapter_placement() {
            Some(place) if at.is_finite() => {
                self.teleport(place.position + Vec3::Y * PUT_BACK_LIFT);
                let (sin, cos) = place.yaw.sin_cos();
                self.look_at(self.camera.position() + Vec3::new(-sin, 0.0, -cos));
            }
            _ => self.fall_out_of_the_level(),
        }
    }

    /// T08-084: every living player of a team who touches an active co-op portal is moved to
    /// the start of the portal's chapter ([`crate::entities`], `entities_portals`), and `dt` seconds of their animations pass.
    pub(super) fn step_portals(&mut self, dt: f32) {
        if !self.is_coop() {
            self.gameplay.rest_portals();
            return;
        }
        self.gameplay.step_portal_looks(dt);
        self.for_each_player(|s| {
            if !s.vitals.is_alive() {
                return;
            }
            let Some(place) = s.gameplay.portal_destination(&s.hit_hull(), s.active.0) else {
                return;
            };
            let feet = s.on_ground(place);
            s.teleport(feet);
            let (sin, cos) = place.yaw.sin_cos();
            s.look_at(s.camera.position() + Vec3::new(-sin, 0.0, -cos));
        });
    }

    /// `place` put on the ground under it, if it asks for that and there is any: the static
    /// world and whatever else stands there, but no character.
    fn on_ground(&mut self, place: ChapterPlacement) -> Vec3 {
        if !place.fall_down {
            return place.position;
        }
        let from = place.position + Vec3::Y * FALL_DOWN_LIFT;
        self.physics.set_dynamic(self.gameplay.standing_colliders());
        let hit = ss2_physics::ballistics::ray_hit(
            &self.physics,
            from,
            Vec3::NEG_Y,
            FALL_DOWN_RANGE,
            &QueryFilter::default(),
        );
        self.gameplay.place_colliders(&mut self.physics);
        hit.filter(|h| !h.started_overlapping)
            .map_or(from, |h| Vec3::new(from.x, from.y - h.distance, from.z))
    }
}

#[cfg(test)]
#[path = "play_checkpoint_tests.rs"]
mod tests;
