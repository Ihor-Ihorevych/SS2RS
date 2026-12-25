//! The breath of a freezing player (T09-318): in the cold of the snow levels (`ss2_game::hazards`) a puff before the
//! player's eyes and a shiver every [`EVERY`] seconds, the stronger the further the player is frozen, as the original's
//! player does. The effect and the sound are the ones the player's parameter file names.
//!
//! **Chosen here**: the puff is drawn as opaque as the player is frozen (what the original's effect does with that number
//! was not found). Only the player at this machine is seen and heard breathing.

use ss2_particles::{EffectHandle, Owner, ParticleSystem};
use ss2_vfs::Vfs;

use crate::particles_view::{EffectFiles, load_file};

/// `ppp_fFreezingExhalePeriod` of the player's parameters, seconds.
const EVERY: f32 = 3.0;
/// `ppp_pefExhalation`.
const PUFF: &str = "Content/SeriousSam2/Effects/Hud/FrozenExhale.pfx";
/// `ppp_pbsExhalation`.
pub(crate) const SHIVER: &str = "Content/SeriousSam2/Sounds/Player/Player_Freezing.wav";

/// When the player breathes out, and the last puff.
#[derive(Debug)]
pub(crate) struct ColdBreath {
    since: f32,
    puff: Option<EffectHandle>,
}

impl Default for ColdBreath {
    fn default() -> Self {
        Self {
            since: EVERY,
            puff: None,
        }
    }
}

/// Read the breath's effect, for a level in which players freeze.
pub(crate) fn prepare(files: &mut EffectFiles, vfs: &dyn Vfs) {
    load_file(files, vfs, PUFF);
}

impl ColdBreath {
    /// Whether a player frozen to `ratio` breathes out in these `dt` seconds.
    fn due(&mut self, ratio: f32, dt: f32) -> bool {
        self.since = (self.since + dt.max(0.0)).min(EVERY);
        let due = ratio > 0.0 && self.since >= EVERY;
        if due {
            self.since = 0.0;
        }
        due
    }

    /// `dt` seconds of a player whose eyes are `eyes` and who is frozen to `ratio` (0 to 1). Returns how loud the shiver
    /// is when one is due.
    pub(crate) fn step(
        &mut self,
        ratio: f32,
        eyes: Owner,
        dt: f32,
        system: &mut ParticleSystem,
        files: &mut EffectFiles,
        vfs: &dyn Vfs,
    ) -> Option<f32> {
        // It stays before the eyes as they turn and walk.
        if let Some(puff) = self.puff {
            system.set_owner(puff, eyes);
        }
        if !self.due(ratio, dt) {
            return None;
        }
        self.puff = load_file(files, vfs, PUFF).map(|effect| {
            let puff = system.spawn(effect, eyes, 1.0, 0, true, true);
            system.set_opacity(puff, ratio);
            puff
        });
        Some(ratio.min(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_freezing_player_breathes_out_every_three_seconds() {
        let mut breath = ColdBreath::default();
        assert!(!breath.due(0.0, 10.0), "not in the warm");
        assert!(breath.due(0.1, 0.1), "at once in the cold");
        let breaths = (0..100).filter(|_| breath.due(0.5, 0.1)).count();
        assert_eq!(breaths, 3, "in ten seconds");
    }

    #[test]
    fn a_game_without_the_puff_still_shivers() {
        let mut breath = ColdBreath::default();
        let mut system = ParticleSystem::new(ss2_particles::SystemConfig::default());
        let (mut files, vfs) = (EffectFiles::new(), ss2_vfs::MemoryVfs::new());
        let mut step = |ratio, dt| {
            let eyes = Owner::default();
            breath.step(ratio, eyes, dt, &mut system, &mut files, &vfs)
        };
        assert_eq!(step(0.0, 1.0), None);
        assert_eq!(step(0.4, 0.1), Some(0.4));
        assert_eq!(step(0.4, 0.1), None);
    }
}
