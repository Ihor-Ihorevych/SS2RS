//! What play would otherwise read the first time it shows, read as the level starts, behind the loading screen
//! (T03-047): every kind of enemy the level can ever have, the spawners' among them, and the weapons the player
//! carries or can find in it, lying or from a spawner. A model read in the frame it appears held that frame for 20
//! to 100 ms. The sounds of these are asked for by `GameSound::begin_level`, the particles read by
//! `LevelParticles::load_fight` and what flies by the upload itself.

use std::time::Instant;

use ss2_game::entities::GameplayWorld;
use ss2_game::weapon_data::{WEAPON_STEMS, WeaponDataCache};
use ss2_game::weapon_switch::{PlayerWeapons, is_doubled};
use ss2_render::Renderer;
use ss2_vfs::Vfs;

use crate::puppet_render::PuppetModelCache;
use crate::viewmodel::ViewModelCache;

/// Fill the caches play takes its models and weapon numbers from. `combo` is the session's combo weapons option: with
/// it any weapon may be in the left hand, without it only the doubled ones.
// The level, the three caches it fills and what the player holds: a struct would only be built for this one call.
#[allow(clippy::too_many_arguments)]
pub(crate) fn preload(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    gameplay: &GameplayWorld,
    puppets: &mut PuppetModelCache,
    weapons: &mut WeaponDataCache,
    views: &mut ViewModelCache,
    inventory: Option<&PlayerWeapons>,
    combo: bool,
) {
    let start = Instant::now();
    let kinds = gameplay.puppet_kinds();
    for (params, _) in &kinds {
        puppets.preload(renderer, vfs, params);
    }
    puppets.load_tools(renderer, vfs, &gameplay.tool_paths());
    let kinds_ms = start.elapsed().as_millis();
    let found = gameplay.level_weapons();
    let owned = inventory.map(PlayerWeapons::owned);
    let mut read = 0;
    for &(index, _) in WEAPON_STEMS {
        // Those he carries and those the level holds. Any other is read when it is first taken up.
        if !owned.is_some_and(|o| o.contains(index)) && !found.contains(&index) {
            continue;
        }
        read += 1;
        weapons.get(vfs, index);
        views.get(renderer, vfs, index, false);
        // The Uzi and the Colt are in both hands.
        if combo || is_doubled(index) {
            views.get(renderer, vfs, index, true);
        }
    }
    tracing::info!(
        kinds = kinds.len(),
        kinds_ms,
        weapons = read,
        ms = start.elapsed().as_millis(),
        "what play needs loaded"
    );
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
        preload(
            &mut renderer,
            &vfs,
            &gameplay,
            &mut puppets,
            &mut weapons,
            &mut views,
            None,
            false,
        );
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
    }
}
