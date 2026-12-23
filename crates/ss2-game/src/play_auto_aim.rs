//! The player's auto-aim in a session (roadmap T09-236, [`crate::auto_aim`] has the rules): which
//! puppet the view has chosen this moment, for the shot to bend towards and for the HUD to ring.

use ss2_physics::ballistics::ray_hit;

use super::PlaySession;
use crate::auto_aim;
use crate::entities::AimedPuppet;

impl PlaySession {
    /// Tell the session what the player holds: whether either hand's weapon allows auto-aim
    /// ([`auto_aim::hands_support`]). The app sets it every frame; a session nobody tells has no
    /// auto-aim.
    pub fn set_auto_aim_hands(&mut self, supported: bool) {
        self.auto_aim_hands = supported;
    }

    /// The player's own auto-aim option (`en_bAutoAiming`, on unless something turns it off: the
    /// profile option is not in this engine).
    pub fn set_auto_aiming(&mut self, on: bool) {
        self.auto_aiming = on;
    }

    /// Whether the player's own auto-aim option is on.
    #[must_use]
    pub const fn auto_aiming(&self) -> bool {
        self.auto_aiming
    }

    /// Put the option and what the hands allow (`(auto_aiming, hands)`) in place of what is set, and give that back:
    /// a host asks for each of its players in turn (T08-092).
    pub fn swap_auto_aim(&mut self, (option, hands): (bool, bool)) -> (bool, bool) {
        (
            std::mem::replace(&mut self.auto_aiming, option),
            std::mem::replace(&mut self.auto_aim_hands, hands),
        )
    }

    /// The puppet the player's auto-aim has chosen now (module docs of [`crate::auto_aim`]): the
    /// one under the straight view ray when the original may aim at it, else the nearest one the
    /// ray passes within the difficulty's margin of and can see. `None` when auto-aim is off, the
    /// hands hold nothing that supports it, or the player is dead or riding.
    #[must_use]
    pub fn auto_aimed(&self) -> Option<AimedPuppet> {
        if !self.auto_aiming
            || !self.auto_aim_hands
            || !self.vitals().is_alive()
            || self.riding().is_some()
        {
            return None;
        }
        let camera = self.aim_camera();
        if let Some(direct) = self.aimed_puppet(&camera).filter(|a| a.marked) {
            return Some(direct);
        }
        let from = camera.position;
        let along = camera.forward();
        let factor = self.difficulty().auto_aim().thousandths() as f32 / 1000.0;
        let candidates = self.gameplay.auto_aim_candidates();
        let reached = auto_aim::in_reach(&candidates, from, along, &self.auto_aim_angle, factor);
        let chosen = reached.iter().find(|c| {
            let way = c.point - from;
            let distance = way.length();
            // Nothing of the level, or the candidate itself, is on the line: another character
            // does not hide it (T09-140).
            ray_hit(
                &self.physics,
                from,
                way,
                distance,
                &crate::hull::past_characters(),
            )
            .is_none_or(|hit| hit.collider == Some(c.key.1))
        })?;
        self.gameplay.aimed_entity(chosen.key.0)
    }
}
