//! Another game in the level that is being played (T02-049): a saved game of it loaded, the level restarted, a host's
//! guests led into it again. What a level is made of (its scene, meshes, textures, collision, the models and sounds of
//! its fights) does not change however it is played, and reading and uploading it all is what a load takes its time
//! for. So that part goes from the game that ends into the one that begins, and the rest, everything a game changes, is
//! made by the same steps as after a whole load: the session from the level's file on the loading thread
//! ([`crate::play::Levels`]), the rest in [`super::App::enter_play`]. The renderer's world is put back to what its
//! upload left ([`WorldUpload::begin_again`]).
//!
//! [`Playing::end`] names every field of a played level and says which side it is on: a new one does not compile until
//! it is there too.
//!
//! Where it cannot be done ([`super::App::begins_again`]: another level, other options that are in the scene or the
//! upload, a lost device, a level that was not entered yet) or something fails on the way, the level is loaded whole.

use std::sync::Arc;
use std::time::Duration;

use ss2_game::weapon_data::WeaponDataCache;
use ss2_render_api::scene_data::TextureData;

use super::entry::Read;
use super::{Phase, Playing};
use crate::debris_view::DebrisView;
use crate::door_render::DoorModelCache;
use crate::game_sound::LevelAudio;
use crate::item_render::ItemModelCache;
use crate::level_session::WorldUpload;
use crate::play::Played;
use crate::projectile_render::ProjectileModels;
use crate::puppet_render::PuppetModelCache;
use crate::viewmodel::ViewModelCache;

/// How long the loading screen of a level that begins again stands at least: a small level is there in a quarter of a
/// second, and the screen would flash up. Ours: the original loads the level whole and shows its screen for as long.
pub(super) const SHOWN_AT_LEAST: Duration = Duration::from_millis(400);

/// What the next game in a level takes over from the one before, besides what the loading thread has
/// ([`Played`]). Nothing of it is known for a level loaded whole ([`Kept::nothing`]).
pub(crate) struct Kept {
    /// The textures of a level that was never uploaded (there is no renderer).
    pub(super) textures: Vec<TextureData>,
    /// The renderer's world the level is in, and what is in it.
    pub(super) uploaded: Option<u64>,
    pub(super) anti_aliasing: Option<u8>,
    pub(super) world: Option<WorldUpload>,
    /// What the entry read into the caches below.
    pub(super) read: Read,
    pub(super) sounds: Option<LevelAudio>,
    pub(super) weapon_cache: WeaponDataCache,
    pub(super) viewmodels: ViewModelCache,
    pub(super) puppet_cache: PuppetModelCache,
    pub(super) item_cache: ItemModelCache,
    pub(super) door_cache: DoorModelCache,
    pub(super) projectile_models: ProjectileModels,
    pub(super) debris: DebrisView,
}

impl Kept {
    /// For a level loaded whole.
    pub(super) fn nothing() -> Self {
        Self {
            textures: Vec::new(),
            uploaded: None,
            anti_aliasing: None,
            world: None,
            read: Read::default(),
            sounds: None,
            // Deathmatch sessions are not modeled yet, so this is always the single-player table
            // (`docs/re/weapon-pickups.md` section 2): the saw, the zap gun and the Colt.
            weapon_cache: WeaponDataCache::new(false),
            viewmodels: ViewModelCache::default(),
            puppet_cache: PuppetModelCache::new(),
            item_cache: ItemModelCache::new(),
            door_cache: DoorModelCache::new(),
            projectile_models: ProjectileModels::default(),
            debris: DebrisView::default(),
        }
    }
}

impl Playing {
    /// This game is over and another begins in its level: what that one takes over.
    fn end(self) -> (Played, Box<Kept>) {
        let Self {
            // The level's: its scene, static collision and navigation mesh, and the effect files, are taken out of these
            // two by the loading thread, which drops the rest of them.
            session,
            particles,
            // Files read into tables; what sounded is forgotten (`LevelAudio::begun_anew`).
            sounds,
            // On the GPU, or caches of files and uploads that play only adds to.
            textures,
            uploaded,
            anti_aliasing,
            world,
            read,
            weapon_cache,
            viewmodels,
            puppet_cache,
            item_cache,
            door_cache,
            projectile_models,
            debris,

            // The next game's own from here on: `enter_play` makes each as after a whole load.
            //
            // Which level this is and what it was loaded from: the same again.
            name: _,
            level_id: _,
            levels: _,
            // The entry was over (`begins_again`).
            entry: _,
            again: _,
            // The clocks.
            animation_time: _,
            particles_clock: _,
            debris_clock: _,
            // The player: what he carries, holds and sees.
            weapons: _,
            late_steps: _,
            first_use: _,
            seat_weapons: _,
            ammo_quiet: _,
            viewmodel: _,
            viewmodel_loaded_for: _,
            left_viewmodel: _,
            left_loaded_for: _,
            sniper_zoom: _,
            bomb_glare: _,
            cutscene: _,
            cutscene_lock: _,
            skip_hint: _,
            hud_state: _,
            // How the game stands and what its players were told.
            team_out: _,
            seen_dead: _,
            seen_over: _,
            team_notes: _,
            said: _,
            ping_marks: _,
            exit_taken: _,
            the_end: _,
            // What is drawn of the session: bound to its enemies, items and doors.
            puppet_draws: _,
            puppet_alive_at_build: _,
            item_batches: _,
            item_draws: _,
            item_count_at_build: _,
            door_batches: _,
            door_draws: _,
            door_built: _,
            vis_things: _,
            script_draw: _,
            pose_memo: _,
            player_body: _,
            seat_bodies: _,
            // What flies, glows and smokes. The few pictures of these are found on the GPU by what they hold
            // (`Renderer::create_texture`), so none is there twice.
            muzzle: _,
            left_muzzle: _,
            diamond_glow: _,
            tracers: _,
            blob_shadows: _,
            debug_draw: _,
            // Made of the scene in no time.
            static_casters: _,
        } = self;
        let kept = Kept {
            textures,
            uploaded,
            anti_aliasing,
            world,
            read,
            sounds: Some(sounds),
            weapon_cache,
            viewmodels,
            puppet_cache,
            item_cache: item_cache.begun_anew(),
            door_cache,
            projectile_models,
            debris: debris.begun_anew(),
        };
        (Played { session, particles }, Box::new(kept))
    }
}

#[cfg(test)]
#[path = "app_again_tests.rs"]
mod tests;

impl super::App {
    /// Whether a load of the level `id` can go on from the game being played: it is the same level of the same files,
    /// as the options would load it now, and all of it is there.
    pub(super) fn begins_again(&self, id: &str) -> bool {
        let Some(Phase::Playing(playing)) = &self.phase else {
            return false;
        };
        let world = self.renderer.as_ref().map(|r| r.world_generation());
        playing.level_id == id
            && Arc::ptr_eq(&playing.levels, &self.levels)
            // The developer mode loads a level again to see what was changed in its files (T02-011b).
            && self.levels.loose().is_none()
            && self.levels.crumbs_level_is(self.game.video.crumbs)
            && playing.entry.is_none()
            && !playing.again
            // A lost device took the level with it; the option for the edges is set before an upload.
            && playing.uploaded == world
            && (world.is_none() || playing.anti_aliasing == self.game.video.anti_aliasing)
            && self.demo.is_none()
    }

    /// End the game being played for another in its level.
    pub(super) fn end_for_another(&mut self) -> Option<(Played, Box<Kept>)> {
        match self.phase.take() {
            Some(Phase::Playing(playing)) => Some(playing.end()),
            other => {
                self.phase = other;
                None
            }
        }
    }
}
