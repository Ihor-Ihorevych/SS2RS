//! A death goes back to the start of the current chapter (T09-209,
//! `docs/re/chapter-restore.md` and `chapter-restore-players.md`).
//!
//! When a chapter becomes current the session keeps a copy of the whole gameplay world. A death
//! with a life left, "Continue Playing" and a fall out of the level put that copy back: enemies,
//! spawners, doors, detectors, props, breakables, pickups and the scripts, each as it was when
//! the chapter began, so the fight can be fought again and whatever the chapter waits for can
//! still happen. The player stands at the chapter's own placement with the chapter's health and
//! armour; the owner of the inventory takes the weapons from [`PlaySession::boot_inventory`],
//! which works from what [`PlaySession::set_checkpoint_carry`] was told. Lives, score, the time
//! played and the secrets found are not taken back, and a treasure or an extra life lying in the
//! level stays taken (`chapter-restore.md` section 3.3).
//!
//! **Stand-in.** The original shuts every entity down and boots it again from the level file,
//! leaving out what belongs to earlier chapters, and runs the scripts from the top with the
//! earlier chapters' `Finished`. A copy of the world differs in what is left over from before
//! the chapter (it is still there) and in a script that was in the middle of something when the
//! chapter began (it goes on from there). A fall out of the level is a stand-in of its own: it
//! does what a death does without taking a life.

use ss2_core::math::Vec3;
use ss2_physics::query::QueryFilter;
use ss2_sim::EntityId;

use super::PlaySession;
use crate::campaign::PlayerCarry;
use crate::entities::{ChapterPlacement, GameplayWorld, player_entity_id};
use crate::flames::Flames;
use crate::items::PlayerPickups;

/// How far above a chapter's placement the search for the ground starts, metres
/// (`chapter-restore-players.md` section 2.8).
const FALL_DOWN_LIFT: f32 = 2.0;

/// How far down the ground is looked for, metres.
const FALL_DOWN_RANGE: f32 = 1000.0;

/// How the level was when the current chapter began.
pub(super) struct Checkpoint {
    chapter: EntityId,
    world: Box<GameplayWorld>,
    pickups: PlayerPickups,
    kills: u32,
    /// What the player held, once the owner of the inventory has said.
    pub(super) carry: Option<PlayerCarry>,
}

impl PlaySession {
    /// Whether a chapter has begun whose weapons are not known yet: the owner of the player's
    /// inventory hands them to [`Self::set_checkpoint_carry`].
    #[must_use]
    pub fn checkpoint_wants_carry(&self) -> bool {
        self.checkpoint.as_ref().is_some_and(|c| c.carry.is_none())
    }

    /// What the player holds as the current chapter begins: a death gives these weapons back.
    /// Kept only while [`Self::checkpoint_wants_carry`].
    pub fn set_checkpoint_carry(&mut self, carry: PlayerCarry) {
        if let Some(checkpoint) = &mut self.checkpoint {
            checkpoint.carry.get_or_insert(carry);
        }
    }

    /// Whether the level was put back since the last call: whatever is drawn or heard of it is
    /// to be made anew.
    pub fn take_restored(&mut self) -> bool {
        std::mem::take(&mut self.restored)
    }

    /// Copy the world if a chapter has become current. A dead player keeps the one before, and
    /// the chapter that ends the level is not one to come back to.
    pub(super) fn mark_checkpoint(&mut self) {
        if !self.vitals.is_alive() || self.gameplay.activated_level_exit().is_some() {
            return;
        }
        let Some(chapter) = self.gameplay.current_chapter() else {
            return;
        };
        if self
            .checkpoint
            .as_ref()
            .is_some_and(|c| c.chapter == chapter)
        {
            return;
        }
        self.checkpoint = Some(Checkpoint {
            chapter,
            world: Box::new(self.gameplay.clone()),
            pickups: self.pickups.clone(),
            kills: self.kills,
            carry: None,
        });
    }

    /// Put the level back to the current chapter's start and the player to its placement; a
    /// level without chapters only puts the player back at its start.
    pub(super) fn return_to_chapter(&mut self) {
        self.return_pending = false;
        if self.drive.is_some() {
            self.dismount();
        }
        let Some(checkpoint) = self.checkpoint.take() else {
            self.respawn();
            return;
        };
        self.gameplay.restore_from(&checkpoint.world);
        self.pickups = checkpoint.pickups.clone();
        self.kills = checkpoint.kills;
        self.checkpoint = Some(checkpoint);
        // The player was on a ride or held something when the chapter began.
        let _ = self.gameplay.leave_ride(player_entity_id(0));
        self.gameplay.release_prop(Vec3::ZERO);
        let solidity = self.gameplay.static_solidity();
        self.physics.set_static_solid(&solidity);
        // What of the fight is the session's own.
        self.projectiles = Default::default();
        self.fx = Default::default();
        self.flames = Flames::new();
        self.impact_marks = Default::default();
        self.last_explosions.clear();
        self.last_kills.clear();
        self.weapon_contacts.clear();
        self.player_hits.clear();
        self.saw_shake = Default::default();
        self.grip = Default::default();
        self.power_ups = crate::power_ups::PowerUpTimers::new();
        self.throw_wound = None;
        self.fire_taken = self.fire_before;
        self.restored = true;
        self.respawn();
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
        self.physics.set_dynamic(self.gameplay.colliders());
        hit.filter(|h| !h.started_overlapping)
            .map_or(from, |h| Vec3::new(from.x, from.y - h.distance, from.z))
    }
}

#[cfg(test)]
#[path = "play_checkpoint_tests.rs"]
mod tests;
