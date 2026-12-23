//! What play would otherwise read the first time it shows, read as the level starts, behind the loading screen
//! (T03-047): every kind of enemy the level can ever have, the spawners' among them, and the weapons the player
//! carries or can find in it, lying or from a spawner. A model read in the frame it appears held that frame for 20
//! to 100 ms. The sounds of these are asked for by `GameSound::begin_level`, the particles read by
//! `LevelParticles::load_fight` and what flies by the entry itself (`app_entry`), which runs these steps a few a
//! frame (T03-095).

use ss2_game::entities::GameplayWorld;
use ss2_game::weapon_data::{WEAPON_STEMS, WeaponDataCache};
use ss2_game::weapon_switch::{PlayerWeapons, is_doubled};
use ss2_render::Renderer;
use ss2_vfs::Vfs;

use crate::puppet_render::PuppetModelCache;
use crate::viewmodel::ViewModelCache;

/// One model to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PlayStep {
    /// A kind of enemy, by its parameter file.
    Kind(String),
    /// A tool a character may hold.
    Tool(String),
    /// A weapon in one hand, by its index and whether it is the left hand.
    Weapon(u16, bool),
    /// The body of a player seen from outside.
    Body,
    /// A weapon in the hands of such a body.
    Held(u16),
}

/// What to read for the level of `gameplay`. `combo` is the session's combo weapons option: with it any weapon may be
/// in the left hand, without it only the doubled ones. `bodies`: players are seen from outside, the others of a co-op
/// game or oneself.
pub(crate) fn steps(
    gameplay: &GameplayWorld,
    inventory: Option<&PlayerWeapons>,
    combo: bool,
    bodies: bool,
) -> Vec<PlayStep> {
    let kinds = gameplay.puppet_kinds();
    let mut out: Vec<PlayStep> = kinds
        .iter()
        .map(|(params, _)| PlayStep::Kind(params.clone()))
        .collect();
    out.extend(gameplay.tool_paths().into_iter().map(PlayStep::Tool));
    if bodies {
        out.push(PlayStep::Body);
    }
    let found = gameplay.level_weapons();
    let owned = inventory.map(PlayerWeapons::owned);
    for &(index, _) in WEAPON_STEMS {
        // Those he carries and those the level holds. Any other is read when it is first taken up.
        if !owned.is_some_and(|o| o.contains(index)) && !found.contains(&index) {
            continue;
        }
        out.push(PlayStep::Weapon(index, false));
        // The Uzi and the Colt are in both hands.
        if combo || is_doubled(index) {
            out.push(PlayStep::Weapon(index, true));
        }
        if bodies {
            out.push(PlayStep::Held(index));
        }
    }
    out
}

impl PlayStep {
    /// Read it into the caches play takes its models and weapon numbers from.
    pub(crate) fn run(
        &self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        puppets: &mut PuppetModelCache,
        weapons: &mut WeaponDataCache,
        views: &mut ViewModelCache,
    ) {
        match self {
            Self::Kind(params) => puppets.preload(renderer, vfs, params),
            Self::Tool(path) => puppets.load_tools(renderer, vfs, std::slice::from_ref(path)),
            Self::Weapon(index, left) => {
                weapons.get(vfs, *index);
                views.get(renderer, vfs, *index, *left);
            }
            Self::Body => crate::puppet_render::preload_body(renderer, vfs, puppets),
            Self::Held(weapon) => {
                crate::puppet_render::preload_held(renderer, vfs, puppets, *weapon);
            }
        }
    }

    /// What the log calls it.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Kind(_) => "enemy",
            Self::Tool(_) => "tool",
            Self::Weapon(..) => "weapon",
            Self::Body => "player",
            Self::Held(_) => "held weapon",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Uzi's and the Colt's `WeaponIndex`, and the auto shotgun's.
    const COLT: u16 = 12;
    const AUTO_SHOTGUN: u16 = 2;

    #[test]
    fn the_jungle_s_enemies_and_weapons_are_read_before_play() {
        let dir = ss2_testkit::require_game_data!();
        let _guard = crate::test_frames::gpu_guard();
        let Ok(mut renderer) = Renderer::new_offscreen((64, 64)) else {
            return;
        };
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
        let level = levels
            .iter()
            .find(|l| l.id == "1_1_jungle")
            .expect("1_1_jungle is in the retail install");
        let mut gameplay = GameplayWorld::new();
        gameplay
            .spawn_level(&vfs.read(&level.wld).unwrap())
            .unwrap();
        let mut puppets = PuppetModelCache::new();
        let mut weapons = WeaponDataCache::new(false);
        let mut views = ViewModelCache::default();
        for step in steps(&gameplay, None, false, true) {
            step.run(&mut renderer, &vfs, &mut puppets, &mut weapons, &mut views);
        }
        let kinds = gameplay.puppet_kinds();
        assert!(!kinds.is_empty(), "the jungle has spawners");
        for (params, _) in &kinds {
            assert!(puppets.holds(params), "{params}");
        }
        // The shotgun is a spawner's: not among the items of the level as it starts.
        assert!(weapons.is_loaded(AUTO_SHOTGUN));
        assert!(views.holds(AUTO_SHOTGUN, false));
        assert!(!views.holds(AUTO_SHOTGUN, true));
        // Not found in this level and not carried: read only if it is ever taken up.
        assert!(!views.holds(COLT, false));
        // The bodies of the players of a co-op game, only when there may be some.
        let count = |bodies| {
            let all = steps(&gameplay, None, false, bodies);
            let of = |s: &&PlayStep| matches!(s, PlayStep::Body | PlayStep::Held(_));
            all.iter().filter(of).count()
        };
        assert_eq!(count(false), 0);
        assert!(count(true) > 1);
    }
}
