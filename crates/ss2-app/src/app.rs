//! The interactive window: the platform loop (`ss2_platform::window::run`, T03-033) drives the app through
//! `PlatformEvent`s; the app routes input to the menus or the game, renders and applies settings effects.
//!
//! "New Game" opens the level picker; a picked level loads on a worker thread behind a progress bar and is then
//! played (T03-037): the walker or the free-fly camera of [`PlaySession`], the mouse captured, Esc for the pause
//! menu, "Quit to Menu" drops the level.
//!
//! Without a usable install the window first shows the data-location wizard (T10-019b, [`WizardScene`]); the menu
//! follows once a folder is chosen. The main menu's "Choose Game Folder..." shows the wizard again (T10-035): a folder chosen there
//! replaces the levels the picker offers, and "Back to Menu" keeps the old ones.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::level_records::LevelRecords;
use ss2_audio::GameAudio;
use ss2_core::input::NavInput;
use ss2_core::settings::Settings;
use ss2_game::bomb_glare::SeriousBombGlare;
use ss2_game::campaign::PlayerCarry;
use ss2_game::chapter_start;
use ss2_game::debug_viz::{self, ImpactMarks};
use ss2_game::difficulty::Difficulty;
use ss2_game::entities::level_id_from_next_level_path;
use ss2_game::play::{Mode, PlaySession, ReadState, UsePrompt};
use ss2_game::projectile::ProjectileWorld;
use ss2_game::rules::GameMode;
use ss2_game::save_game::SaveTotals;
use ss2_game::settings::{GameSettings, SpeechSettings, applied_settings_over};
use ss2_game::sniper_zoom::SniperZoom;
use ss2_game::weapon_data::{AmmoKind, WeaponDataCache, weapon_ammo};
use ss2_game::weapon_state::{WeaponEvent, recoil_duration};
use ss2_game::weapon_switch::{
    AutoChangeWeapon, Hand, InventoryEvent, PlayerWeapons, SwitchRequest,
};
use ss2_platform::clipboard::SystemClipboard;
use ss2_platform::nav::StickNavigator;
use ss2_platform::system_ui::SafeInsets;
use ss2_platform::window::{PlatformApp, PlatformWindow, WindowConfig};
use ss2_platform_api::{
    AppControl, AppHandler, Binding, FrameInfo, GamepadAxis, GamepadButton, InputEvent, KeyCode,
    LifecycleEvent, MouseButton, PlatformEvent, PlatformPaths, ResolvedMode, WindowMode,
};
use ss2_render::{Renderer, WorldBatch};
use ss2_render_api::quality::{DynamicResolution, QualitySettings, ShadowQuality};
use ss2_render_api::scene_data::TextureData;
use ss2_render_api::texture_sampling::WorldSampling;
use ss2_render_api::{DebugCategory, DebugColor, DebugDraw, Projection};
use ss2_ui::data_wizard::WizardInput;
use ss2_ui::devconsole::LineKind;
use ss2_ui::hud::{
    AmmoShown, CounterShown, CrosshairShown, DEFAULT_CROSSHAIR_SIZE, HudState, ScopeShown,
    TimerShown, VehicleAmmoShown, VehicleShown,
};
use ss2_ui::level_select::{LevelPicker, PickerCommand};
use ss2_ui::profile_screen::ProfileScreen;
use ss2_ui::slot_screen::{SlotMode, SlotScreen};
use ss2_ui::{Canvas, Color, DrawList, Menu, MenuCommand, UiInput, Vec2, theme};
#[cfg(doc)]
use ss2_world::scene::LevelScene;

use crate::controls::{self, InHand, KeyMap};
use crate::crosshair::{CrosshairChoice, RIDE_SIGHT, keep_unchosen};
use crate::cutscene_view::CutsceneView;
use crate::dev_console::{self, ConsoleRequest, DevConsole, Picture};
use crate::door_render::{self, DoorDraws, DoorModelCache};
use crate::frame_limit::{self, FrameLimiter, ScreenRate, ScreenWait};
use crate::frame_stats::{self, FrameStats, Stage};
use crate::game_sound::{AppAudio, LevelAudio};
use crate::hud_view::{self, HudView};
use crate::input::{WheelRest, WizardKeys, nav_for_button, nav_for_key};
use crate::item_render::{self, ItemDraws, ItemModelCache};
use crate::late_steps::{LateSteps, Numbers};
use crate::level_end::LevelEnd;
use crate::level_session::{PoseMemo, SKY, WorldUpload, pose_attachments, pose_skinned_memo};
use crate::loading_screen::LoadingScreen;
use crate::menu_view::{self, MenuView, Place};
use crate::mover_render;
use crate::movie_screen::MovieScreen;
use crate::muzzle::{Muzzle, Sight, ViewModelSlots};
use crate::on_disk::Unwritten;
use crate::options;
use crate::particles_view::LevelParticles;
use crate::play::{Levels, LoadedLevel, Loading, draw_hud};
use crate::play_input::PlayControls;
use crate::projectile_render::{Bodies, ProjectileModels};
use crate::puppet_render::{self, PuppetDraws, PuppetModelCache};
use crate::scenery_render;
use crate::script_anim::{self, STATIC_MODEL_FADE, ScriptDraw};
use crate::state::{AppState, Effects, Scene};
use crate::viewmodel::{self, Posed, ViewModelCache, WeaponViewModel};
use crate::vis_things::VisThings;
use crate::wizard_scene::{ImportOffer, Outcome, SceneMaker, WizardScene};
use crate::{profiling, screenshot};
use ss2_game::save_game::SaveGame;
use ss2_ui::side_actions::Side;
use ss2_ui::statistics_screen::StatisticsSound;

#[path = "app_again.rs"]
pub(crate) mod again;
#[path = "app_links.rs"]
pub(crate) mod app_links;
#[path = "app_updates.rs"]
mod app_updates;
#[path = "app_cheats.rs"]
mod cheats;
#[path = "app_console_audio.rs"]
mod console_audio;
#[path = "app_coop_menu.rs"]
pub(crate) mod coop_flow;
#[path = "app_dedicated.rs"]
mod dedicated;
pub(crate) use dedicated::take_argument as take_dedicated_argument;
#[path = "app_demos.rs"]
pub(crate) mod demos;
#[path = "app_device.rs"]
mod device;
#[path = "app_entry.rs"]
mod entry;
#[path = "app_files.rs"]
mod files_flow;
#[path = "app_keyboard.rs"]
mod keyboard;
#[path = "app_language.rs"]
mod language;
#[path = "low_memory.rs"]
mod low_memory;
#[path = "app_mods.rs"]
pub(crate) mod mods_flow;
#[path = "app_movies.rs"]
pub(crate) mod movies;
#[path = "app_net_options.rs"]
mod net_flow;
#[path = "app_netricsa.rs"]
pub(crate) mod netricsa;
#[path = "app_profiles.rs"]
mod profile_flow;
#[path = "app_saves.rs"]
mod saves;
#[path = "screen_rest.rs"]
mod screen_rest;
#[path = "app_setup.rs"]
mod setup_screen;
#[path = "app_slots.rs"]
pub(crate) mod slots_screen;
#[path = "app_touch.rs"]
mod touch;
#[path = "app_touch_edit.rs"]
mod touch_edit;
#[path = "app_trouble.rs"]
mod trouble;
use crate::touch_overlay::TouchPrefs;
use ss2_platform::touch_controls::TouchControls;

/// What the game scene is doing.
enum Phase {
    /// Choosing a level.
    Picking(LevelPicker),
    /// Loading one, behind [`App::loading_screen`].
    Loading(Loading),
    /// Playing one.
    Playing(Box<Playing>),
}

/// A frame's sounds of the level (T06-024): the ears at the camera, the sound entities' commands, the weapon's delayed
/// sounds, and the lines a script made the players say, written and heard. The playing frame runs it, and in a co-op
/// game so does the frame under the pause menu or Netricsa's page (T09-853).
fn level_sounds(
    sound: &mut AppAudio,
    hud: &mut HudView,
    speech: &SpeechSettings,
    vfs: Option<&dyn ss2_vfs::Vfs>,
    playing: &mut Playing,
    dt: f32,
) {
    // T06-024: the ears at the camera, the sound entities' commands, the weapon's delayed sounds.
    let ears = playing
        .cutscene
        .listener(playing.session.gameplay(), playing.animation_time as f32);
    sound.frame(
        &mut playing.sounds,
        &mut playing.session,
        playing.weapons.as_ref().and_then(PlayerWeapons::current),
        vfs,
        dt,
        ears.as_ref(),
    );
    // T08-175: the guns of the others that are one long sound while the trigger is held. Also when the last of them is gone: it is
    // here that his gun falls silent.
    if let Some(vfs) = vfs {
        // A guest hears of the triggers ([`NetEvent::WeaponFired`]); a host sees the keys.
        if !playing.session.is_replica() {
            let me = playing.session.local_player();
            for slot in playing.session.seated().into_iter().filter(|s| *s != me) {
                if let Some(weapon) = playing.session.trigger_of(slot) {
                    sound.other_trigger(&mut playing.sounds, vfs, slot, weapon);
                }
            }
        }
        let cache = &mut playing.weapon_cache;
        let mut spin_up = |w| cache.get(vfs, w).map_or(0.0, |d| d.timing.spin_up_time);
        sound.other_guns(&mut playing.sounds, vfs, &playing.session, &mut spin_up, dt);
    }
    // T09-073: lines a level script made the player say (`SayNetricsa`/`SayPlayer`):
    // queued on the HUD (T10-003), which shows each for its stay.
    let me = playing.session.local_slot();
    playing.said.step(dt);
    if !playing.session.vitals().is_alive() {
        playing.said.clear();
        // T09-892: and who was talking to him or for him stops in the middle of the word.
        sound.clear_speech(&mut playing.sounds);
    }
    for line in playing.session.gameplay_mut().take_script_messages() {
        // T08-055: a line to another seat is not for this screen.
        if !line.clear && !line.is_for(me) {
            continue;
        }
        // T09-538: `ClearConversation`.
        if line.clear {
            playing.said.clear();
            hud.clear_conversation();
            sound.clear_speech(&mut playing.sounds);
            continue;
        }
        tracing::info!(
            speaker = ?line.speaker,
            text = %line.text,
            stay = line.stay,
            "script message"
        );
        // T10-141: the Game options' boxes say which speakers are written and which are heard.
        // T10-160: and a dead player gets neither. The icon goes with the writing.
        let alive = playing.session.vitals().is_alive();
        let (written, heard) = hud_view::line_reaches(
            alive,
            speech.subtitles_of(line.speaker),
            speech.voice_of(line.speaker),
        );
        if written {
            hud.say(hud_view::talker_of(line.speaker), &line.text, line.stay);
        }
        // With the subtitles off the voice alone is a line too.
        if written || (heard && line.sound.is_some()) {
            playing.said.say(&line);
        }
        // T06-030: and heard.
        if let Some(spoken) = &line.sound
            && heard
        {
            // T06-069: a character's line comes from where he stands, in his own voice.
            match line.puppet {
                Some(who) => {
                    let world = playing.session.gameplay();
                    sound.say_as(&mut playing.sounds, vfs, world, who, spoken);
                }
                None => sound.say(&mut playing.sounds, line.speaker, spoken),
            }
        }
        // T09-286: a found secret's jingle.
        if let Some(jingle) = &line.jingle {
            sound.jingle(&mut playing.sounds, jingle);
            // T09-092: the finder's Netricsa icon stays for the message and half a second.
            if written {
                hud.show_netricsa_for(line.stay + 0.5);
            }
        }
    }
}

/// The host's events that have no queue of their own, on a client (a host has none). The playing frame takes them, and so
/// does the frame under the pause menu or Netricsa's page, so that nothing piles up to play at once when it closes
/// (T09-853). Gives the movie of the campaign's end when the host has ended it.
fn client_events(
    sound: &mut AppAudio,
    hud: &mut HudView,
    chat: &mut crate::chat::Chat,
    vfs: Option<&dyn ss2_vfs::Vfs>,
    playing: &mut Playing,
    coop: &mut crate::coop_app::CoopApp,
) -> Option<String> {
    use ss2_game::play::coop_replication::NetEvent;
    let local = coop
        .client_slot()
        .unwrap_or_else(|| playing.session.local_player());
    let mut end = None;
    for event in playing.session.take_replica_events() {
        match event {
            NetEvent::PlayerHurt { slot, amount, from } if slot == local => {
                // T08-079: the flash is on the side the harm came from, as in one's own game.
                let camera = playing.session.camera();
                let towards = from.map(|d| {
                    [
                        d.dot(camera.right()),
                        d.dot(camera.up()),
                        d.dot(camera.forward()),
                    ]
                });
                hud.hit(f32::from(amount), towards);
            }
            // T10-014b: what somebody said.
            NetEvent::Chat { slot, text } => {
                let name = playing.session.player_name(slot).unwrap_or("");
                // T10-209: the seat of a host that nobody plays on is the server's own voice.
                let server =
                    slot == ss2_game::coop::PlayerSlot::HOST && nobody_hosts(&playing.session);
                if server {
                    let said = ss2_ui::own_text::say_of_a_server(hud.strings(), &text);
                    chat.heard(name, &said);
                } else {
                    chat.heard(name, &text);
                }
                sound.menu_sound(crate::menu_view::CHAT_SOUND);
            }
            // T09-012: a place somebody marked.
            NetEvent::Ping { slot, at, enemy } => {
                let name = playing.session.player_name(slot).unwrap_or("");
                playing.ping_marks.add(slot, name, at, enemy);
                sound.menu_sound(crate::menu_view::MOVE_SOUND);
            }
            // T10-077: who died, and of what.
            NetEvent::PlayerDied { slot, cause } => {
                let name = |s| playing.session.player_name(s);
                let line = crate::team_notes::death_line(hud.strings(), slot, cause, name);
                playing.team_notes.tell(line);
            }
            // T08-045: what the host seat took, with the amount it gave.
            NetEvent::ItemTaken { slot, effect, full } if slot == local => {
                hud.picked(&effect, full);
                // T09-894: the snapshot says nothing of a weapon he had already.
                if let ss2_game::items::ItemEffect::Weapon { index, .. } = effect
                    && let Some(weapons) = playing.weapons.as_mut()
                {
                    weapons.receive_again(index);
                }
            }
            // T08-049: the host's next level is announced by the host loop; this client follows it.
            // T08-048: the host's statistics screen follows: its silence is not a lost connection.
            NetEvent::LevelExit(_) => coop.note_host_level_over(),
            // T08-023b: every player is out of lives; the host's screen decides what next.
            NetEvent::TeamOutOfLives => playing.team_out = true,
            NetEvent::ChapterRestored { .. } => playing.team_out = false,
            NetEvent::PlayerRespawned { slot } if slot == local => {
                playing.team_out = false;
            }
            // T09-269: the host ended the campaign: this screen plays the same sequence.
            NetEvent::CampaignEnd(movie) => {
                coop.note_host_level_over();
                end = Some(movie);
            }
            // T08-048: a Serious Bomb's white-out: full for the own bomb, weaker for another's.
            NetEvent::BombExploded { slot } => {
                let scale = if slot == local { 1.0 } else { OTHER_BOMB_GLARE };
                playing.bomb_glare = Some((playing.first_use.glare(), 0.0, scale));
            }
            // T08-043: the other players' shots are heard where they stand.
            NetEvent::WeaponFired { slot, weapon }
                if !playing.session.suppress_host_weapon_event(slot) =>
            {
                if let Some(info) = playing.session.player_info(slot)
                    && let Some(vfs) = vfs
                {
                    let at = info.feet + ss2_core::math::Vec3::Y * 1.6;
                    sound.weapon_fired_at(&mut playing.sounds, vfs, weapon, at);
                    sound.other_trigger(&mut playing.sounds, vfs, slot, weapon);
                    // T08-048: and the flash at their muzzle.
                    if let Some(body) = playing.seat_bodies.get_mut(&slot) {
                        let now = playing.animation_time as f32;
                        body.remote_fired(now);
                        // T09-730: the word of a held trigger comes before the
                        // beam does.
                        let data = playing.weapon_cache.get(vfs, weapon);
                        let delay = data.map_or(0.0, |d| d.timing.spin_up_time);
                        body.remote_beam(weapon, now, delay);
                    }
                }
            }
            _ => {}
        }
    }
    // T08-113: he has risen, so the team plays on: the word of it may have been said while his connection was down. Not
    // merely alive: "out of lives" may be here before the snapshot he is dead in.
    let dead = !playing.session.vitals().is_alive();
    if std::mem::replace(&mut playing.seen_dead, dead) && !dead {
        playing.team_out = false;
    }
    // T08-114: nor is a team out that somebody with lives has joined: he is watched now, like any teammate.
    let over = playing.session.game_over();
    if std::mem::replace(&mut playing.seen_over, over) && !over {
        playing.team_out = false;
    }
    end
}

/// A frame of the weapons of the other seats of a hosted session, with what is heard and seen of their shots.
fn seats_fire(
    sound: &mut AppAudio,
    vfs: Option<&dyn ss2_vfs::Vfs>,
    playing: &mut Playing,
    dt: f32,
) {
    // T08-041: the other seats of a hosted session fire from their own inputs.
    if playing.session.has_remote_seats()
        && let Some(vfs) = vfs
    {
        playing
            .seat_weapons
            .step(&mut playing.session, &mut playing.weapon_cache, vfs, dt);
        // T08-043: the host hears the shots of the other seats where they stand.
        // T08-048: another seat's Serious Bomb whites the host's view out too, but weaker.
        if !playing.seat_weapons.take_bombed().is_empty() {
            playing.bomb_glare = Some((playing.first_use.glare(), 0.0, OTHER_BOMB_GLARE));
        }
        for (slot, weapon, _) in playing.seat_weapons.take_fired() {
            if let Some(info) = playing.session.player_info(slot) {
                let at = info.feet + ss2_core::math::Vec3::Y * 1.6;
                sound.weapon_fired_at(&mut playing.sounds, vfs, weapon, at);
            }
            // T08-048: and the flash at their muzzle.
            if let Some(body) = playing.seat_bodies.get_mut(&slot) {
                let now = playing.animation_time as f32;
                body.remote_fired(now);
                body.remote_beam(weapon, now, 0.0);
            }
        }
    }
}

/// Whether the combo wielding switch is refused now: while riding, with the hands full or
/// through the sniper's scope.
fn dual_barred(session: &PlaySession, zoom: Option<&SniperZoom>) -> bool {
    session.weapons_put_down() || session.hands_busy() || zoom.is_some_and(SniperZoom::is_zoomed)
}

struct Playing {
    session: PlaySession,
    /// This level's sounds (T06-024): its sound entities and the player's weapon.
    sounds: LevelAudio,
    name: String,
    /// The level's id: "Restart Level" (T09-054) loads it again, and so does a GPU device rebuild for its textures.
    level_id: String,
    /// The level's textures until they are on the GPU (T02-021): the first upload takes them and they are dropped
    /// there, so the level keeps no CPU copy of its texels; the scene holds white stand-ins in their place
    /// ([`LevelScene::take_textures`]). An upload after a device rebuild reads them again
    /// ([`crate::play::Levels::reload_textures`]).
    textures: Vec<TextureData>,
    /// The renderer's world generation right after this level was uploaded; another value means it must be
    /// uploaded again (a GPU device rebuild dropped it).
    uploaded: Option<u64>,
    /// The player's anti-aliasing option as the level was uploaded with it.
    anti_aliasing: Option<u8>,
    /// The install and mods the level was loaded from.
    levels: Arc<Levels>,
    /// The upload and the reading of models still going on (T03-095): the world stands until it is done.
    entry: Option<entry::Entry>,
    /// The level is on the GPU as the game before left it, and is to be put back to how it begins (T02-049).
    again: bool,
    /// What the entry has read, for another game in the level.
    read: entry::Read,
    /// What [`upload_with`] put on the GPU, kept to re-pose attachments every frame ([`pose_attachments`]) without
    /// recreating any mesh; `None` before the first upload.
    world: Option<WorldUpload>,
    /// Seconds of play so far, summed from frame deltas while playing (not paused): the time of every animated
    /// placement's default animation (T04-044).
    animation_time: f64,
    /// The player's own weapon inventory, current weapon and pending switch (T09-036); `None`
    /// when there is no game data to load weapon files from at all (the test room) — the frame
    /// then simply shows no weapon, the same fallback [`viewmodel`] already had.
    weapons: Option<PlayerWeapons>,
    /// Backs `weapons`' own [`PlayerWeapons::step`]/`request_switch` calls: loading a weapon's
    /// `.ep` files and model is too slow to repeat every frame, so each is kept once loaded
    /// (`ss2_game::weapon_data::WeaponDataCache` module docs).
    weapon_cache: WeaponDataCache,
    /// T08-041: the weapons of the other seats of a hosted session.
    seat_weapons: crate::seat_weapons::SeatWeapons,
    /// T08-045: seconds since a co-op client last held a fire key (its own ammunition count runs ahead of
    /// the snapshot's until then).
    ammo_quiet: f32,
    /// `weapons`' current weapon's view-model on the GPU, kept to re-pose it every frame without reloading;
    /// `None` while it has not been loaded yet, could not be loaded (`viewmodel::load_weapon_viewmodel` logs
    /// why), or there is no current weapon at all.
    viewmodel: Option<WeaponViewModel>,
    /// The same for the left hand's weapon (T09-037), and what it was loaded for.
    left_viewmodel: Option<WeaponViewModel>,
    left_loaded_for: Option<(u16, u64)>,
    left_muzzle: Muzzle,
    /// The view models read for this upload of the level.
    viewmodels: ViewModelCache,
    /// What is read in play, without a frame waiting for it, and the numbers it would ask for once (T03-109).
    late_steps: LateSteps,
    first_use: Numbers,
    /// `(weapon, renderer generation)` [`viewmodel`] was loaded for; a mismatch (a switch finished, or a device
    /// rebuild that dropped every GPU handle) means it must be loaded again.
    viewmodel_loaded_for: Option<(u16, u64)>,
    /// The sniper rifle's zoom (T09-015): loaded from the sniper's file the first time the right
    /// mouse button asks for it while the sniper is held; `None` until then.
    sniper_zoom: Option<SniperZoom>,
    /// The Serious Bomb's white-out in progress (T09-015k): how it looks and the seconds since the bomb went off.
    bomb_glare: Option<(ss2_game::bomb_glare::SeriousBombGlare, f32, f32)>,
    /// T08-023b: the host said every player is out of lives; this client reads "Game over" until the host goes on.
    team_out: bool,
    /// T08-113: whether this co-op client's player was dead when it last looked.
    seen_dead: bool,
    /// T08-114: whether the team was out of lives when it last looked.
    seen_over: bool,
    /// The lines of a conversation that are still to be said, for a save (T09-875).
    said: crate::said_lines::SaidLines,
    /// T09-775: the team's deaths as this player is told them.
    team_notes: crate::team_notes::TeamNotes,
    /// T09-012: the places the team marked.
    ping_marks: crate::ping_marks::PingMarks,
    /// Debug visuals for live shots (T09-039): a cross per live projectile and a fading mark per
    /// hitscan/explosion impact, redrawn fresh from `session`'s own state every frame in
    /// `App::redraw`. Kept here, not on `App`, so leaving the level drops it along with
    /// everything else in `Playing` instead of needing an explicit clear.
    debug_draw: DebugDraw,
    /// Puppet models resolved and uploaded so far (T09-040), keyed by their own `.ep` path; reset
    /// (along with `puppet_draws` and `puppet_alive_at_build`) whenever the level (re-)uploads, since a GPU
    /// device rebuild drops every handle it holds.
    puppet_cache: PuppetModelCache,
    /// Which living puppet draws with a real model right now (T09-040), and where in the
    /// renderer's one skinned pool, appended after `world`'s own [`WorldUpload::base_skinned`];
    /// `crate::debug_viz::draw_puppets` falls back to the debug box for every other living puppet.
    puppet_draws: PuppetDraws,
    /// `(alive, corpses)` the last time [`puppet_render::rebuild`] ran; `None` forces a rebuild (a
    /// fresh upload, or the very first frame). Puppets never spawn mid-level in this slice
    /// (`ss2_game::entities` module docs), only die, and a death moves one from the first count to
    /// the second in the same tick (roadmap T09-004: a corpse now lingers, module docs on
    /// `puppet_render::rebuild`) — `puppet_render::rebuild` is cheap to call again either way (its
    /// own cache hits avoid re-reading or re-uploading anything already resolved).
    puppet_alive_at_build: Option<(u64, usize)>,
    /// Item models resolved and uploaded so far (T09-061), keyed by their own model path; reset
    /// (along with `item_draws` and `item_count_at_build`) whenever the level (re-)uploads, since
    /// a GPU device rebuild drops every handle it holds — the same convention `puppet_cache`
    /// already uses.
    item_cache: ItemModelCache,
    /// The still-in-the-world items' own static batches (T09-061, `item_render::rebuild`), one
    /// per resolved model's own part, each instanced once per item placement that shares it;
    /// drawn after the level's own batches (`crate::level_session::pose_attachments`), the same
    /// list until the next rebuild.
    item_batches: Arc<[WorldBatch]>,
    /// Which still-in-the-world item draws with a real model right now (T09-061);
    /// `crate::debug_viz::draw_items` falls back to the debug box for every other item.
    item_draws: ItemDraws,
    /// What the items and props were the last time [`item_render::rebuild`] ran: how many items,
    /// the props' revision and the items' revision (one falling or thrown moves); `None` forces
    /// a rebuild (a fresh upload, or the very first frame). `item_render::rebuild` is cheap to
    /// call again (its own cache hits avoid re-reading or re-uploading anything already
    /// resolved).
    item_count_at_build: Option<(usize, u64, u64)>,
    /// Door models resolved and uploaded so far (T07-055), keyed by their own model path; reset
    /// (along with `door_batches`, `door_draws` and `door_built`) whenever the level (re-)uploads,
    /// same convention as `puppet_cache`/`item_cache`.
    door_cache: DoorModelCache,
    /// The still-drawn doors' own static batches (T07-055, `door_render::rebuild`'s non-skinned
    /// doors), given to `pose_attachments` every frame with what else moves.
    door_batches: Vec<WorldBatch>,
    /// Which doors draw with a real model right now, and every skinned one's own slot in the
    /// renderer's skinned pool (T07-055, `door_render::rebuild`); `door_render::pose` re-poses
    /// every skinned slot each frame from its door's own live `DoorRuntime::openness`.
    door_draws: DoorDraws,
    /// Whether `door_render::rebuild` has already run for this level's own upload; `false` forces
    /// it once (doors never spawn or despawn mid-level, `ss2_game::mechanisms` module docs, so
    /// unlike puppets/items there is no per-frame count to watch).
    door_built: bool,
    /// Which of the level's items, props and doors are in a vis group, and where each stood at the start (T04-145,
    /// `crate::vis_things`).
    vis_things: VisThings,
    /// The clips level scripts started on static models and characters (T09-106, `script_anim`).
    script_draw: ScriptDraw,
    /// The palettes `pose_skinned_memo` has put into the renderer (T09-281): cleared whenever the skinned pool is.
    pose_memo: PoseMemo,
    /// The view of a cutscene camera while one plays (T09-107, `cutscene_view`).
    cutscene: CutsceneView,
    /// What a cutscene leaves of the player's controls (T09-580, T09-581).
    cutscene_lock: crate::cutscene_view::CutsceneLock,
    /// The prompt that says which key skips a cutscene (T10-021).
    skip_hint: crate::cutscene_view::SkipHint,
    /// What the HUD shows, as `App::advance` last read it from the session (T10-003).
    hud_state: HudState,
    /// The level's exit has been taken (T09-025b): it is taken once.
    exit_taken: bool,
    /// T09-020g: seconds "THE END" still shows after the scripts asked for the campaign's end
    /// sequence (`macTheEndSequence`).
    the_end: f32,
    /// The level's particle effects (T04-013, `particles_view`): its effect entities, stepped and drawn every frame
    /// from the gameplay state; `None` without game data.
    particles: Option<LevelParticles>,
    /// The bodies of the projectiles in flight (T04-056).
    projectile_models: ProjectileModels,
    /// The glow of the crystals of the Kleerofski arena (T09-264).
    diamond_glow: crate::diamond_glow::DiamondGlow,
    /// What the weapon's shots show at its muzzle (T04-050).
    muzzle: Muzzle,
    /// The `animation_time` the particles were last stepped to.
    particles_clock: f64,
    /// The pieces of the models that broke (T09-160), and when they were last moved.
    debris: crate::debris_view::DebrisView,
    /// The tracers of the player's shots (T09-014).
    tracers: crate::tracers::Tracers,
    /// The blob shadows' disc (T05-100).
    blob_shadows: crate::blob_shadow::BlobShadows,
    /// The level's static models that cast a blob shadow (T05-102).
    static_casters: Vec<crate::blob_shadow::Caster>,
    debris_clock: f64,
    /// Sam's own body, drawn while the view is behind him (T09-222).
    player_body: puppet_render::PlayerBody,
    /// T08-041: the bodies of the other players of a hosted session, and the seats they were built for.
    seat_bodies: std::collections::BTreeMap<ss2_game::coop::PlayerSlot, puppet_render::PlayerBody>,
}

/// **T09-020g, stand-in**: how long "THE END" shows when the scripts ask for the campaign's end
/// sequence, in place of its movies and statistics screen.
const THE_END_SECONDS: f32 = 10.0;
/// The level "New Game" starts the campaign with.
const FIRST_LEVEL: &str = "1_1_jungle";

/// Start `session`'s level at its chapter called `name` (`--chapter`, T09-020g); a name the level
/// has no chapter of on its chain is logged and the level starts at its first chapter.
fn start_at_chapter(session: &mut PlaySession, name: &str) {
    let gameplay = session.gameplay_mut();
    let found: Vec<ss2_sim::EntityId> = gameplay
        .named_entities()
        .filter(|(_, n)| n.eq_ignore_ascii_case(name))
        .map(|(id, _)| id)
        .collect();
    if found.into_iter().any(|id| gameplay.set_start_chapter(id)) {
        tracing::info!(chapter = name, "the level starts at a chosen chapter");
    } else {
        tracing::warn!(
            chapter = name,
            "no chapter of that name on the level's chain"
        );
    }
}

/// What the HUD shows of `playing` right now (T10-003): the player's health and armour, the ammunition of the
/// weapon in hand (`WeaponData::ammo_kind`; a weapon with none, like the Colt, shows no ammunition), lives and
/// score, and the crosshair. Nothing is shown while a cutscene camera is the view. The crosshair is the player's
/// own choice of picture, size and colour (`crosshair`, T10-040) or the ride's sight (T10-218), hidden while the player is dead or carries a thing, while the
/// sniper is zoomed (`CPlayerPuppetEntity::ShouldShowCrosshair` and the sniper's own override) or when
/// `hud_bShowCrosshair` is off.
fn hud_state_of(
    playing: &mut Playing,
    vfs: Option<&dyn ss2_vfs::Vfs>,
    aimed: Option<&ss2_game::entities::AimedPuppet>,
    vertical_weapons_list: bool,
    crosshair: &CrosshairChoice,
) -> HudState {
    let cutscene = playing.session.gameplay().current_camera().is_some();
    let zoomed = playing
        .sniper_zoom
        .as_ref()
        .is_some_and(SniperZoom::is_zoomed);
    let alive = playing.session.vitals().is_alive();
    // T09-162: a ride's guns have no ammunition and the weapon in hand is put away; so it is
    // while the hands carry a prop (T09-158).
    let riding = playing.session.weapons_put_down() || playing.session.hands_busy();
    let ammo = (|| {
        if riding {
            return None;
        }
        let weapons = playing.weapons.as_ref()?;
        let index = weapons.current()?;
        let kind = playing.weapon_cache.get(vfs?, index)?.ammo_kind?;
        Some(AmmoShown {
            icon: hud_view::ammo_icon(kind),
            count: Some(weapons.ammo().count(kind)),
        })
    })();
    // T09-037: the left hand's, only when it uses another kind than the right's.
    let left_ammo = (|| {
        if riding {
            return None;
        }
        let weapons = playing.weapons.as_ref()?;
        let vfs = vfs?;
        let right = playing.weapon_cache.get(vfs, weapons.current()?)?.ammo_kind;
        let left = weapons.left_weapon()?;
        let kind = playing.weapon_cache.get(vfs, left)?.ammo_kind;
        hud_view::left_ammo_kind(right, kind).map(|kind| AmmoShown {
            icon: hud_view::ammo_icon(kind),
            count: Some(weapons.ammo().count(kind)),
        })
    })();
    // T09-185: the weapon list, gone with the weapon itself (a ride, a prop in hand, death).
    let weapon_list = (|| {
        if riding || !alive {
            return None;
        }
        let weapons = playing.weapons.as_ref()?;
        let selection = weapons.selection(&mut playing.weapon_cache, vfs?)?;
        Some(hud_view::weapon_list(&selection, vertical_weapons_list))
    })();
    // T09-230: in a ride the vehicle element shows the ride's health with its picture, in place
    // of the player's health and armour (`CVehicleSimpleHudElement`): once he sits, not while he climbs (T09-897).
    let vehicle = playing.session.seated_ride().and_then(|ride| {
        let gameplay = playing.session.gameplay();
        let puppet = gameplay.puppet(ride)?;
        let icon = gameplay
            .ride_profile(ride)
            .and_then(|profile| profile.icon.clone());
        Some(VehicleShown {
            health: puppet.health,
            max_health: puppet.max_health,
            icon: crate::hud_assets::vehicle_icon(icon.as_deref()),
        })
    });
    // T09-246: and the shots it has left (`CVehicleAmmoSimpleHudElement`): its primary count, shown
    // while the count is not -1 (a script's `macSetPrimaryAmmo`), with the ride's ammunition picture.
    let vehicle_ammo = playing.session.seated_ride().and_then(|ride| {
        let gameplay = playing.session.gameplay();
        let count = gameplay.ride_ammo(ride, 0)?;
        let icon = gameplay
            .ride_profile(ride)
            .and_then(|profile| profile.ammo_icon.clone());
        Some(VehicleAmmoShown {
            count,
            icon: crate::hud_assets::ride_ammo_icon(icon.as_deref()),
        })
    });
    let mode = playing.session.game_mode();
    let frozen = mode.frozen_at().is_some();
    // T09-191: an enemy under the crosshair gives it its health colour.
    let under = aimed.map(|a| hud_view::health_color(a.health_ratio));
    HudState {
        visible: !cutscene,
        on_camera: cutscene,
        health: playing.session.health(),
        max_health: ss2_game::player::MAX_HEALTH,
        armor: playing.session.armor(),
        max_armor: ss2_game::player::MAX_ARMOR,
        // T10-043: while diving, once half the breath is used.
        air: playing.session.air_bar(),
        // T09-144: and the frost of the cold.
        freezing: playing.session.freezing_ratio(),
        // T10-039: the world info's countdown.
        timer: playing
            .session
            .gameplay()
            .timer_bar()
            .map(|(left, total)| TimerShown { left, total }),
        // T10-055: and its script counter.
        counter: playing
            .session
            .gameplay()
            .counter_bar()
            .map(|(count, target)| CounterShown { count, target }),
        ammo,
        left_ammo,
        grenades: playing
            .weapons
            .as_ref()
            .filter(|_| !playing.session.weapons_put_down())
            .map(|w| w.ammo().count(AmmoKind::HandGrenades)),
        // T09-802: a player who went on without lives sees neither element, as in the original.
        lives: if frozen { None } else { mode.lives_left() },
        score: (!frozen).then(|| mode.score()),
        // T09-892: nor with a thing in his hands. T10-218: in a ride that puts his weapons down it is the ride's own sight, whose
        // size the caller sets; none while he climbs.
        crosshair: if !alive || zoomed || playing.session.hands_busy() {
            None
        } else if playing.session.weapons_put_down() {
            playing.session.seated_ride().map(|_| CrosshairShown {
                index: RIDE_SIGHT,
                size: DEFAULT_CROSSHAIR_SIZE,
                color: under.unwrap_or(Color([1.0; 4])),
            })
        } else {
            crosshair.show.then_some(CrosshairShown {
                index: crosshair.index,
                size: crosshair.size_share(),
                color: under.unwrap_or(crosshair.color),
            })
        },
        weapons: weapon_list,
        vehicle,
        vehicle_ammo,
    }
}

/// The radar (T09-291) around the local player, when `place` puts it on the screen.
fn radar_of(
    playing: &Playing,
    place: ss2_game::radar::RadarPlace,
    offset: i16,
    camera: &ss2_render_api::Camera,
) -> Option<ss2_ui::hud::RadarShown> {
    use ss2_game::radar::RadarCharacter;
    let corner = place.corner_moved(offset)?;
    let session = &playing.session;
    let feet = session.feet();
    let gameplay = session.gameplay();
    // What the player rides is left out.
    let ride = session.riding();
    let puppets = gameplay
        .alive_puppets()
        .filter(|p| Some(p.entity) != ride)
        .map(|p| RadarCharacter {
            position: p.position,
            alignment: p.alignment,
            present: true,
            invulnerable: p.invulnerable,
        });
    // The other players of a co-op run are friends on the radar.
    let others = other_seats(session).into_iter().filter_map(|slot| {
        let info = session.player_info(slot)?;
        Some(RadarCharacter {
            position: info.feet,
            alignment: ss2_game::entities::Alignment::Good,
            present: info.alive,
            invulnerable: false,
        })
    });
    let radar = ss2_game::radar::radar(
        place,
        feet,
        camera.forward(),
        &gameplay.radar_points(),
        puppets.chain(others),
    )?;
    Some(hud_view::radar_shown(corner, &radar))
}

/// The sniper's scope while the rifle is zoomed (T09-015m): the zoom factor, the distance to what the view ray meets,
/// the weapon's readiness and the wheel's turn (`ss2_ui::hud::scope`).
fn scope_of(
    playing: &Playing,
    aimed: Option<&ss2_game::entities::AimedPuppet>,
    camera: &ss2_render_api::Camera,
) -> Option<ScopeShown> {
    use ss2_game::weapon_state::WeaponState;
    let zoom = playing.sniper_zoom.as_ref().filter(|z| z.is_zoomed())?;
    let ready = playing
        .weapons
        .as_ref()
        .and_then(PlayerWeapons::machine)
        .is_some_and(|m| matches!(m.state(), WeaponState::Idle | WeaponState::Boring));
    Some(ScopeShown {
        zoom: zoom.zoom_factor(),
        // T09-323: the original reads the distance of the player's view ray, which stops at any surface (wall,
        // floor, prop) as well as at a puppet.
        distance: playing.session.view_ray_distance(camera),
        ready,
        // T09-323: a puppet under the ray tints the wheel with its health colour (the colour the crosshair takes).
        aimed_color: aimed.map(|a| hud_view::health_color(a.health_ratio)),
        wheel_angle: zoom.progress() * std::f32::consts::TAU,
    })
}

/// How a level ended (T09-913): the exit its chapters name, or the scripts' end of the campaign.
struct LevelOver {
    /// The level the exit leads to; `None` at the campaign's end and where the exit names a level this game lacks.
    next: Option<String>,
    /// The exit names a level the game does not have (mods, a partial install): its name.
    missing: Option<String>,
    /// The ending movie of the campaign's end sequence.
    end_movie: Option<String>,
}

/// The level's end, if it came this frame: the level-change exit (`PlaySession::level_exit`, the chapter's own
/// `en_strNextLevel`), taken once (T09-025b; T10-020b: its statistics come first), and the campaign's end sequence
/// (T09-020g, `chapter-restore-players.md` section 6: the level's outro movies, the statistics, then the ending movie
/// with the credits; no movie is played here, and the world goes on once the sequence is over). One path for the frame
/// that plays and, in a co-op game, for the one under a menu or Netricsa's page (T09-913).
fn take_level_end(playing: &mut Playing, levels: &Levels, dt: f32) -> Option<LevelOver> {
    let mut over = None;
    if !playing.exit_taken
        && let Some(path) = playing.session.level_exit()
    {
        let named = level_id_from_next_level_path(path);
        let next = named
            .clone()
            .filter(|id| levels.entries().iter().any(|e| e.id == *id));
        let missing = next
            .is_none()
            // T08-161: a host may send any text.
            .then(|| {
                let name = levels.shown_name(named.as_deref().unwrap_or(path));
                name.chars().take(80).collect::<String>()
            });
        let stats = playing.session.stats();
        tracing::info!(
            level = %playing.name,
            next_level = ?next,
            score = stats.score,
            kills = stats.kills,
            time = stats.time,
            "level complete"
        );
        playing.exit_taken = true;
        over = Some(LevelOver {
            next,
            missing,
            end_movie: None,
        });
    }
    for movie in playing.session.gameplay_mut().take_end_sequence() {
        tracing::info!(
            level = %playing.name,
            movie = %movie,
            "the end sequence: the outro, the statistics, then the ending movie"
        );
        playing.the_end = THE_END_SECONDS;
        over.get_or_insert(LevelOver {
            next: None,
            missing: None,
            end_movie: None,
        })
        .end_movie = Some(movie);
    }
    playing.the_end = (playing.the_end - dt).max(0.0);
    over
}

/// `playing`'s own state as a [`PlayerCarry`], for the level it is leaving to (T09-025b).
fn carry_from_playing(playing: &Playing) -> PlayerCarry {
    let vitals = playing.session.vitals();
    chapter_start::carry_of(playing.weapons.as_ref(), vitals.health(), vitals.armor())
}

/// T09-209: after the level went back to the chapter's start, what the app keeps of the old one is
/// dropped; what is keyed on the world's own counters follows by itself. T09-913: and so is a conversation that was
/// going on: its lines (the ones a save would say again), the HUD's queue and the voice, the way a death ends it.
fn drop_what_was_restored(playing: &mut Playing, hud: &mut HudView, sound: &mut AppAudio) -> bool {
    let restored = playing.session.take_restored();
    if restored {
        playing.said.clear();
        hud.clear_conversation();
        sound.clear_speech(&mut playing.sounds);
        playing.script_draw = Default::default();
        playing.pose_memo.clear();
        playing.sniper_zoom = None;
        // T03-104: the pieces and trails in flight go, what was read for them stays: the first enemies that burst after
        // each death of the player held the frame until their pieces were read again.
        playing.debris = std::mem::take(&mut playing.debris).begun_anew();
        playing.tracers.forget();
    }
    restored
}

/// The session's combo weapons option: the command line's `--combo-weapons`, or the options menu's row (T09-192).
fn combo_option(flag: bool, settings: &ss2_core::settings::Settings) -> bool {
    flag || settings.combo_weapons
}

/// T09-203: after a death or a continue the current chapter gives the weapons and ammunition anew.
/// The player starts in the view the options prefer, as at every boot of the original; the old
/// weapons go without a word, so what they showed and sounded ends here (T09-855).
fn reboot_player(
    playing: &mut Playing,
    vfs: Option<&dyn ss2_vfs::Vfs>,
    combo_weapons: bool,
    third_person: bool,
    sound: &mut AppAudio,
) {
    let Some(boot) = playing.session.take_boot() else {
        return;
    };
    playing.session.set_third_person(third_person);
    playing.muzzle.clear();
    playing.left_muzzle.clear();
    for left in [false, true] {
        playing.player_body.beam_switched(left, false, 0.0);
    }
    sound.drop_weapon_loops(&mut playing.sounds);
    let before = carry_from_playing(playing);
    let (Some(vfs), Some(start)) = (vfs, playing.session.boot_inventory(boot, &before)) else {
        return;
    };
    if playing.weapons.is_none() {
        return;
    }
    let mut weapons = chapter_start::armed(
        &start,
        viewmodel::DEFAULT_WEAPON,
        AutoChangeWeapon::OnlyIfStronger,
        &mut playing.weapon_cache,
        vfs,
    );
    weapons.set_combo_weapons(combo_weapons);
    playing.session.sync_weapon_rules(&mut weapons);
    tracing::info!(?boot, ammo = ?start.ammo, "the chapter's inventory after a death");
    playing.weapons = Some(weapons);
}

/// The seats whose bodies are drawn: every one but the local player's (T08-041).
/// T08-045: seconds with no fire key down after which a co-op client takes the host's ammunition count.
const AMMO_QUIET: f32 = 0.5;

/// T08-145: a join whose host's name is being looked up (the address is known when the thread answers).
struct PendingJoin {
    args: crate::coop_runtime::CoopArgs,
    lookup: crate::coop_resolve::Lookup,
}

/// What the player leaves the co-op wait with (the title shows it, the Join form takes it for a game the player gave up).
const LEFT_COOP: &str = "Left the co-op game";

/// Whether `input` is the press that leaves the co-op waiting screen (Escape, B or Start on a pad, or what is Back on a
/// mouse).
fn wait_leave_pressed(input: &InputEvent) -> bool {
    matches!(
        input,
        InputEvent::Key {
            key: KeyCode::Escape,
            pressed: true,
            ..
        } | InputEvent::GamepadButton {
            button: GamepadButton::Start | GamepadButton::East,
            pressed: true,
            ..
        } | InputEvent::MouseButton {
            button: MouseButton::Right | MouseButton::Back,
            pressed: true,
        }
    )
}

/// How strong the white-out of another player's Serious Bomb is, next to the own bomb's (T08-048).
const OTHER_BOMB_GLARE: f32 = 0.5;

/// The glare colour `age` seconds after a bomb, its opacity scaled by `scale` (the own bomb is 1).
fn bomb_glare_shown(glare: &SeriousBombGlare, age: f32, scale: f32) -> Option<[f32; 4]> {
    glare
        .color_at(age)
        .map(|[r, g, b, a]| [r, g, b, a * scale.clamp(0.0, 1.0)])
}

fn other_seats(session: &ss2_game::play::PlaySession) -> Vec<ss2_game::coop::PlayerSlot> {
    let local = session.local_player();
    session
        .seated()
        .into_iter()
        .filter(|s| *s != local)
        .collect()
}

struct App {
    state: AppState,
    menu: Menu,
    /// Reused every frame, so that drawing a screen allocates nothing (`docs/UI_BUDGET.md`).
    draw_list: DrawList,
    /// The pictures and the frame of the screen a level loads behind (T10-009b).
    loading_screen: LoadingScreen,
    /// T03-138: when the system last said memory is short, and what the answer gave back.
    low_memory: low_memory::LowMemory,
    /// T03-167: whether the phone's graphics driver brings the game down.
    driver_watch: crate::driver_watch::DriverWatch,
    /// T03-168: how long a game that stands has not been touched.
    screen_rest: screen_rest::ScreenRest,
    /// The program is asked to end from outside its window (T03-174, [`crate::stopped`]).
    stop_asked: Arc<std::sync::atomic::AtomicBool>,
    /// T03-169: what the log has said of the shots and the models.
    fight_log: crate::fight_log::FightLog,
    /// The menus in the original's look (T10-047).
    menu_view: MenuView,
    /// T10-020b: the statistics of the level just ended, on screen until "Continue".
    level_end: Option<LevelEnd>,
    /// The story movie that plays over everything, while one does (T06-011, `app_movies`).
    movie: Option<MovieScreen>,
    /// What follows the movie that plays.
    movie_after: movies::MovieAfter,
    /// Whether movies play at all: off in a run with a frame limit and with `SS2_SKIP_MOVIES=1`.
    movies_on: bool,
    /// T08-171: what the movie on the screen has to do with the one the team watches.
    movie_seat: crate::coop_showing::Seat,
    /// T10-014b: what the players of a co-op game say, and the line being typed.
    chat: crate::chat::Chat,
    /// T10-046: whether a level just loaded waits for a key: in an interactive run that opened on the menu.
    asks_key: bool,
    /// Where the level being entered is with that key.
    start_key: entry::StartKey,
    /// How many more pictures of the level just entered are drawn under the loading screen (T03-046).
    covered: u8,
    /// The program's own opening movies (`boot.ogv`) have not played yet: set at the start of an interactive run that opens on
    /// the menu, taken by the first frame that can show them.
    boot_movies: bool,
    /// The ending movie the scripts asked for, played after the statistics.
    pending_end_movie: Option<String>,
    /// T09-269: the campaign's end sequence runs (outro, statistics, ending movie); it ends in the main menu.
    campaign_ending: bool,
    /// The end sequence being played is the one a co-op host ended: the saves here are none of that game's.
    campaign_of_host: bool,
    /// The level being loaded is a campaign start or a level change: its episode and intro movies play once it is in.
    entry_movies: bool,
    /// The finger that stands for the mouse in the menus, scrolls a list and long-presses (T03-004, T03-051, `app_touch`).
    touch_menu: ss2_platform::touch_menu::MenuTouch,
    /// The finger that scrolls Netricsa's page in a level (it is no mouse), and what is left over of a line.
    touch_page: ss2_platform::touch_menu::MenuTouch,
    page_scroll: touch::PageScroll,
    /// The on-screen controls in a level (T03-009, `app_touch`): whether they are on, and the controls once a level asked.
    touch_prefs: TouchPrefs,
    touch_arranged: crate::touch_options::Arranged,
    /// Pixels to the inch of the display when the player says (`SS2_PPI`), for a look at a phone's menus on a PC (T03-106).
    ppi: Option<f32>,
    /// A notice over whatever is on the screen (a file that could not be written, `crate::write_trouble`; a link that could
    /// not be opened, `app_links`) and until when it stays up.
    notice: Option<(std::borrow::Cow<'static, str>, Instant)>,
    /// The look for a new version of the game, and its download (T12-029).
    updates: app_updates::Updates,
    /// The processor draws the picture, and the player has not been told (T10-199).
    slow_picture: bool,
    /// Who plays the co-op game, to tell who joins and leaves (T10-041).
    team_roll: crate::team_notes::Roll,
    /// The keyboard on the screen (T10-153, `app_keyboard`).
    keyboard: ss2_ui::touch_keyboard::TouchKeyboard,
    /// `touch.toml`, where the touch settings are kept (beside the settings file).
    touch_path: Option<PathBuf>,
    touch_controls: Option<TouchControls>,
    /// The screen on which the player drags the controls about, while it is open (T03-105, `app_touch_edit`).
    touch_editor: Option<ss2_platform::touch_edit::TouchEditor>,
    /// The frame the controls are drawn into each frame.
    touch_frame: ss2_ui::hud::HudFrame,
    /// Their pictures (T03-094).
    touch_art: crate::touch_art::TouchArt,
    /// What the touch controls feed in is the app's own, not the player's: the mouse stand-in leaves it alone.
    touch_synthetic: bool,
    /// A pad's combo weapons button (T10-206).
    pad_combo: crate::pad_combo::PadCombo,
    /// Whether the mouse events being handled are a menu finger's ([`app_touch`]): it acts when lifted.
    finger_click: bool,
    /// The mouse's left button that went down over a menu and is not up yet: whether it has already clicked what it
    /// went down on. `None` for one that went down elsewhere (the fire button of a game a menu opened over).
    menu_press: Option<bool>,
    /// A canvas for tests, which have no window.
    #[cfg(test)]
    test_canvas: Option<Canvas>,
    /// The left mouse button is down as a finger (the mouse stands in for one).
    mouse_finger_down: bool,
    /// Whether the window has the focus (a movie stops while it has not): the system's word, less the time the app
    /// spends in the background.
    window_focused: bool,
    /// What the system last said about the focus, and whether the app is in the background (Android takes the window
    /// away, T03-008): `window_focused` is the one when the other is not.
    os_focused: bool,
    in_background: bool,
    /// The window has no area (minimised, T03-101): nothing can be drawn and nobody looks, so a level in play is held.
    minimised: bool,
    /// The in-game HUD (T10-003): its assets, lines, flashes and the frame it draws over the world.
    hud: HudView,
    settings_path: Option<PathBuf>,
    screenshot_dir: Option<PathBuf>,
    capture_pending: bool,
    window: Option<PlatformWindow>,
    renderer: Option<Renderer>,
    /// The left stick, for menu navigation with key-repeat.
    stick: StickNavigator,
    stick_xy: (f32, f32),
    /// T10-005b: the D-pad as a stick (`x` right, `y` up, each -1, 0 or 1) and its key repeat: a held direction steps a menu again and again.
    dpad_xy: (f32, f32),
    dpad: StickNavigator,
    /// The mouse wheel's notches not yet spent moving a menu's focus.
    menu_wheel: f32,
    /// The same of the weapons, and of the lines of Netricsa's page (T03-163).
    weapon_wheel: WheelRest,
    page_wheel: WheelRest,
    /// Whether the stick has been neutral since play last held it: a stick already pushed when a menu opens (strafing) steps nothing until it is let go once.
    stick_armed: bool,
    /// The keys whose fresh press came while a menu had the keyboard. A repeat of any other key was held down before (the strafe key of the moment the
    /// pause menu opened) and is dropped: it must not walk a slider.
    menu_keys: std::collections::HashSet<KeyCode>,
    /// Time since start, summed from frame deltas (for the stick's repeat).
    clock: Duration,
    cursor: Vec2,
    frames_left: Option<u32>,
    exit: bool,
    failure: Option<String>,
    /// T08-040: the co-op connection of a `--host` / `--connect` run; `None` in a single-player run.
    coop: Option<crate::coop_app::CoopApp>,
    /// What the window title last said about it.
    coop_status: String,
    /// T08-043: why a co-op client leaves for the menu (taken at the start of the next frame).
    coop_leave: Option<String>,
    /// A co-op run ended: the flags do not start another connection with the next level.
    coop_done: bool,
    /// T08-044: the co-op screen of the main menu, while it is up.
    coop_screen: Option<ss2_ui::coop_menu::CoopMenu>,
    /// T08-044: the settings the co-op screen chose, taken when its level starts (the flags' own are `coop_runtime::launch_args`).
    coop_menu_args: Option<crate::coop_runtime::CoopArgs>,
    /// T08-044: the name last typed on the co-op screen.
    coop_name: Option<String>,
    /// T08-062: the remembered join address and name, and whether a join came from the form.
    coop_ux: coop_flow::CoopUx,
    /// T08-044: the connection was started from the co-op screen (leaving to the menu closes it).
    coop_from_menu: bool,
    /// T08-049: a co-op client is connected (or connecting) and waits for the host to name the level; nothing is loaded yet.
    coop_wait: bool,
    /// T08-145: a join whose host is a name that is being looked up on a thread (the wait is `coop_wait`, the connection starts when
    /// the address is known).
    coop_lookup: Option<PendingJoin>,
    /// T08-044: the other players' names on the screen this frame.
    name_tags: Vec<crate::name_tags::NameTag>,
    /// T08-048: the co-op scoreboard's rows while its key is held (else empty).
    scoreboard: Vec<crate::scoreboard::Row>,
    /// T08-061: the lines of a dead co-op player watching a teammate (else `None`).
    spectating: Option<[String; 2]>,
    levels: Arc<Levels>,
    /// The developer mode's watch over loose files (T02-011b).
    hot_reload: crate::app_hot_reload::Watch,
    /// The sound system and what keeps it in step with the game (T06-024, `crate::game_sound`).
    sound: AppAudio,
    phase: Option<Phase>,
    controls: PlayControls,
    /// Whether the last key or button pressed was a pad's: the on-screen button pictures follow it (T10-054).
    pad_in_use: bool,
    /// The pad the player used last (T10-166): only its going pauses the game.
    pad_id: Option<ss2_platform_api::GamepadId>,
    /// Where the mouse rested when it was first heard of while a pad was in use, window pixels.
    pointer_rest: std::cell::Cell<Option<Vec2>>,
    /// The keyboard on the screen is typing: its keys are the app's own.
    typing_on_screen: bool,
    /// What the Controls tab's **Defaults** return to: the standard keys with the player's profile over them.
    key_defaults: KeyMap,
    /// Where the player's rebound keys are saved (`bindings.toml`).
    bindings_path: Option<PathBuf>,
    /// The crosshair in force (T10-040): the profile's choice with what the player chose on the settings screen over it.
    crosshair: CrosshairChoice,
    /// The crosshair of the active profile alone (T10-070): what the settings screen's rows show until the player picks something.
    profile_crosshair: CrosshairChoice,
    /// `--level NAME`: load this level at the first frame (after the wizard, when it shows).
    start_level: Option<String>,
    /// `--chapter NAME` (T09-020g): the first level loaded starts at its chapter of this name
    /// instead of its first one (`GameplayWorld::set_start_chapter`).
    start_chapter: Option<String>,
    /// The first-run wizard, shown before everything else while it is here.
    wizard: Option<WizardScene>,
    wizard_keys: WizardKeys,
    /// Makes the wizard for "Choose Game Folder..."; `None` without a configuration folder to remember the choice in.
    choose_folder: Option<SceneMaker>,
    /// The wizard showing was opened from the menu: quitting it goes back there instead of leaving.
    wizard_from_menu: bool,
    /// Everything the options screen edits, as in force now (T04-052): the settings file's values and the options file's. `state.settings` has the
    /// settings file's share; the rest is only here.
    game: GameSettings,
    /// Where the options file is, beside the settings file; `None` when there is no settings file to sit beside.
    options_path: Option<PathBuf>,
    /// What the files must not get of what is in force for a while: a display under its countdown, the command line (T10-193).
    on_disk: crate::on_disk::OnDisk,
    /// Files that have a change waiting to be written, because a slider is still in the player's hand (T10-193).
    unwritten: Unwritten,
    /// The options screen is shown in the old language still, and is built again once nothing waits on it (T10-193).
    relabel_options: bool,
    /// The player has chosen a graphics quality before (it is in the options file): otherwise `window_ready` picks the tier from the adapter.
    quality_chosen: bool,
    /// The player has chosen a window size before: otherwise the window keeps the size it opened with.
    resolution_chosen: bool,
    /// What the install's `Sam2.ini` holds of the display gamma ramp (T04-107): its colour biases and level count are always used, its gamma, brightness
    /// and contrast until the player has chosen one of those rows.
    install_ramp: ss2_render::GammaRamp,
    /// Graphics quality (roadmap T04-020b, T04-020, T04-052): the options file's, or the tier picked from the adapter in `window_ready`
    /// (`ss2_render::gpu::DeviceReport::default_quality_tier`) when the player has not chosen; changed by the options screen.
    quality: QualitySettings,
    /// Lowers `quality.render_scale` when frames run long, fed one real frame time per frame
    /// (`FrameInfo::delta`) below; rebuilt in `window_ready` once `quality`'s ceiling is known.
    dynres: DynamicResolution,
    /// **T09-025b**: the outgoing level's carried-over player state
    /// ([`ss2_game::campaign::PlayerCarry`]), set by `App::advance` right before the
    /// `Playing` phase it was read from is dropped for a `Loading` one, and merged with the next
    /// level's chapter start by [`App::enter_play`]. `None` for every load that is not a level
    /// change (a fresh pick, "Restart Level").
    pending_carry: Option<PlayerCarry>,
    /// T09-913: the level's exit names a level this game does not have (its name), until the statistics are left.
    next_missing: Option<String>,
    /// T08-004: this is a server (`dedicated`).
    dedicated: Option<dedicated::Dedicated>,
    /// T08-022c: what the other players of a co-op game bring into the level being loaded, by name.
    pending_team: Vec<(String, PlayerCarry)>,
    /// T09-577: a chapter has begun, and the automatic save is to be made of it.
    autosave_due: bool,
    /// T09-912: the game being played was begun from the list of "Custom Level", not from "New Game": it writes no automatic save,
    /// which is the campaign's.
    custom_run: bool,
    /// T10-045: the saved game to lay over the level being loaded (module `saves`).
    pending_load: Option<(SaveGame, ReadState)>,
    /// T10-094: the player profiles; `None` in a run that has no configuration folder to keep them in.
    profiles: Option<crate::profiles::ProfileStore>,
    /// The profile list, while it is up over the main menu.
    profile_screen: Option<ProfileScreen>,
    /// T10-095: the page of the player's settings, set aside while a page of another screen it links to is up.
    profile_trip: profile_flow::ProfileTrip,
    /// T10-033: the save or load list, while it is up over a menu.
    slots: Option<SlotScreen>,
    /// The single player set-up screen (T10-164), over the level list or the difficulty screen.
    setup: Option<setup_screen::Setup>,
    /// The demo being watched (T10-165); it has the whole screen.
    demo: Option<demos::Demo>,
    /// The level whose picture the list shows now.
    slots_picture: Option<String>,
    /// T10-045: where the saves are; `None` in a run that keeps nothing.
    save_dir: Option<PathBuf>,
    /// The mod page and where its choice is kept (T13-007).
    mods_page: mods_flow::ModsPage,
    /// `--debug-shots`: draw the debug marks of shots over the game ([`draw_shot_marks`]). Off by default.
    debug_shots: bool,
    /// `--combo-weapons`: the session's combo weapons option (T09-037), as well as the settings' own
    /// `combo_weapons` ([`combo_option`]).
    combo_weapons: bool,
    /// What the cursor was last asked to be (tests have no window to ask).
    #[cfg(test)]
    cursor_captured: std::cell::Cell<bool>,
    /// Whether the free cursor was last asked to show.
    #[cfg(test)]
    pointer_shown: std::cell::Cell<bool>,
    /// The stage times of the frames of play: for the hitches in the log, and with `SS2_FRAME_STATS=1` the whole report
    /// ([`FrameStats`]).
    stats: Option<FrameStats>,
    /// T10-007b: the developer console and the frame-rate overlay (the back quote key).
    dev: DevConsole,
    /// T10-130: the options' "Maximum FPS".
    frame_limiter: FrameLimiter,
    /// T03-129: a phone's screen, which can hold the limit itself.
    screen_rate: ScreenRate,
    /// T03-130: the wait for the screen, before the next frame's input.
    screen_wait: ScreenWait,
    /// T03-129: what the render scale is chosen by, from frame to frame.
    scale_input: crate::gpu_scale::ScaleInput,
}

/// The debug marks of shots (T09-039), drawn only when `switched_on` (T04-060): a yellow cross on every live
/// projectile (their models are drawn without it, T04-056) and a red cross drawn over everything where each shot hit
/// or burst.
fn draw_shot_marks(
    debug: &mut DebugDraw,
    projectiles: &ProjectileWorld,
    impacts: &ImpactMarks,
    switched_on: bool,
) {
    if switched_on {
        debug_viz::draw_projectiles(debug, projectiles, DebugColor::YELLOW);
        impacts.draw(debug, DebugColor::RED);
    }
}

/// The settings for this run: the saved file (or the platform defaults when there is none), then
/// the `--set KEY=VALUE` overrides from the command line.
///
/// # Errors
/// The message of the first invalid override.
pub(crate) fn effective_settings(
    path: Option<&Path>,
    overrides: &[String],
) -> Result<Settings, String> {
    let mut settings = path
        .map(Settings::load_from)
        .unwrap_or_else(|| Settings::for_platform(ss2_core::settings::PlatformClass::current()));
    settings.apply_overrides(overrides).map_err(|e| {
        let is_setting = |text: &String| {
            let key = text.split_once('=').map_or(text.as_str(), |(key, _)| key);
            ss2_core::settings::OVERRIDE_KEYS.contains(&key.trim())
        };
        if overrides.iter().all(is_setting) {
            return e.to_string();
        }
        let rules = ss2_game::settings::RULE_ROWS.join(", ");
        format!("{e}; rules of the game: {rules}")
    })?;
    Ok(settings)
}

/// The rule and the value of a `--set RULE=VALUE` (T08-132, `ss2_game::settings::RULE_ROWS`).
fn rule_of(text: &str) -> Option<(&str, &str)> {
    let (id, value) = text.split_once('=')?;
    let rule = (id.trim(), value.trim());
    ss2_game::settings::RULE_ROWS
        .contains(&rule.0)
        .then_some(rule)
}

/// `game` with the rules of a game that `--set` names.
///
/// # Errors
/// The message of the first one that does not take its value.
pub(crate) fn with_rules(
    mut game: ss2_game::settings::GameSettings,
    overrides: &[String],
) -> Result<ss2_game::settings::GameSettings, String> {
    for (id, value) in overrides.iter().filter_map(|text| rule_of(text)) {
        game = game
            .with_rule(id, value)
            .map_err(|e| format!("--set {id}={value}: {e}"))?;
    }
    Ok(game)
}

/// What a run of the window starts with besides the settings.
pub(crate) struct RunOptions<'a> {
    /// Exit after this many frames (automated smoke test).
    pub smoke_frames: Option<u32>,
    /// The `--set KEY=VALUE` overrides.
    pub overrides: &'a [String],
    /// Settings and capture locations of an interactive run.
    pub paths: Option<&'a PlatformPaths>,
    /// The levels the picker offers.
    pub levels: Levels,
    /// `--level NAME`: go straight into this level.
    pub start_level: Option<String>,
    /// `--chapter NAME` (T09-020g): start that level at its chapter of this name.
    pub start_chapter: Option<String>,
    /// The first-run wizard to show first (no usable install was found).
    pub wizard: Option<WizardScene>,
    /// Where the wizard remembers the chosen folder (`data_location::store_path`); without it the menu cannot open the wizard.
    pub data_store: Option<PathBuf>,
    /// The game's sound system (T06-024); `None` when there is none.
    pub audio: Option<GameAudio>,
    /// `--dedicated` (T08-004): serve a co-op game without a window.
    pub dedicated: bool,
    /// `--debug-shots`: draw the debug marks of shots.
    pub debug_shots: bool,
    /// `--combo-weapons`: a different weapon may be held in each hand.
    pub combo_weapons: bool,
}

/// The sound device the player chose, read from the files of the profile [`run`] will use, so that the engine can open it
/// at once.
pub(crate) fn chosen_output_device(paths: Option<&PlatformPaths>) -> Option<String> {
    let profile = paths.map(|paths| {
        let store = crate::profiles::ProfileStore::open(&paths.config_dir, &paths.save_dir);
        store.paths(store.active()).settings
    });
    let settings = profile.or_else(Settings::default_path)?;
    let options = options::options_file(&settings);
    options::load(&Settings::default(), Some(&options))
        .game
        .output_device
}

/// Where the mod choice of the profile in use is, and the first profile's, which a profile without its own shares.
pub(crate) fn mod_stores(paths: Option<&PlatformPaths>) -> (Option<PathBuf>, Option<PathBuf>) {
    let own = paths.and_then(|paths| {
        let store = crate::profiles::ProfileStore::open(&paths.config_dir, &paths.save_dir);
        let settings = store.paths(store.active()).settings;
        settings.parent().map(crate::mod_choice::store_path)
    });
    let shared = paths.map(|p| crate::mod_choice::store_path(&p.config_dir));
    (own, shared)
}

/// The scope of a player who holds it ends; one that is switched stays.
fn let_go_of_scope(zoom: &mut Option<SniperZoom>, mode: ss2_ui::accessibility::HoldMode) {
    if mode == ss2_ui::accessibility::HoldMode::Hold
        && let Some(zoom) = zoom
    {
        zoom.deactivate();
    }
}

/// Run the interactive app.
pub(crate) fn run(options: RunOptions<'_>) -> Result<(), String> {
    // T10-094: the player's files are those of the profile that was in use last (the first one's are where they always were).
    let profiles = options
        .paths
        .map(|paths| crate::profiles::ProfileStore::open(&paths.config_dir, &paths.save_dir));
    let in_use = profiles.as_ref().map(|store| store.paths(store.active()));
    let settings_path = in_use
        .as_ref()
        .map(|p| p.settings.clone())
        .or_else(Settings::default_path);
    // T08-132: the rules of a game have no place in the settings file, so `--set` puts them in below.
    let (rules, overrides): (Vec<String>, Vec<String>) = options
        .overrides
        .iter()
        .cloned()
        .partition(|text| rule_of(text).is_some());
    let settings = effective_settings(settings_path.as_deref(), &overrides)?;
    let mut config = WindowConfig {
        fullscreen: settings.fullscreen,
        icon: crate::app_icon::window_icon(),
        ..WindowConfig::default()
    };
    let mut app = App::new(
        settings,
        settings_path,
        options
            .paths
            .map(|paths| paths.save_dir.join("screenshots")),
        options.smoke_frames,
        options.levels,
    );
    let file_game = app.game.clone();
    app.game = with_rules(std::mem::take(&mut app.game), &rules)?;
    app.on_disk.force_rules(&file_game, &app.game);
    // T04-052: the window starts in the mode the options file has (borderless or exclusive fullscreen, or a window).
    config.display = app.game.video.display_request();
    app.sound = AppAudio::new(options.audio);
    app.sound
        .set_extra_volumes(app.game.audio.voice, app.game.audio.ui);
    app.sound
        .set_voice_attenuation(app.game.audio.voice_attenuation());
    app.sound.set_max_sounds(app.game.audio.max_sounds);
    app.sound.set_output_device(app.game.output_device.clone());
    app.start_level = options.start_level;
    app.start_chapter = options.start_chapter;
    app.debug_shots = options.debug_shots;
    app.save_dir = in_use.map(|p| p.saves);
    app.mods_page.set_stores(mod_stores(options.paths));
    // T05-008: where the renderer keeps its pipeline cache (Vulkan only), with the other rebuildable data. Set before
    // the window's renderer is made; a file there that cannot be used is ignored and written anew.
    ss2_render::gpu::set_pipeline_cache_dir(options.paths.map(|p| p.cache_dir.join("pipelines")));
    if cfg!(target_os = "android")
        && let Some(paths) = options.paths
    {
        app.driver_watch = crate::driver_watch::DriverWatch::begin(&paths.cache_dir);
        if app.driver_watch.wants_opengl() {
            tracing::warn!("the game died in use at its last starts: trying OpenGL");
            ss2_render::gpu::prefer_opengl(true);
        }
    }
    app.profiles = profiles;
    app.refresh_continue();
    app.combo_weapons = options.combo_weapons;
    // The story movies play in an interactive run; a run with a frame limit (the smoke and headless runs) and
    // `SS2_SKIP_MOVIES=1` (the original's `sam_bSkipMovies`) play none.
    app.movies_on = options.smoke_frames.is_none()
        && !std::env::var("SS2_SKIP_MOVIES").is_ok_and(|v| !v.is_empty() && v != "0");
    app.asks_key = app.movies_on && app.start_level.is_none();
    app.stats = Some(FrameStats::from_env());
    app.wizard = options.wizard;
    // The original plays its opening movies when the program starts on its menu; a level named on the command line starts
    // at once.
    app.boot_movies = app.movies_on
        && app.start_level.is_none()
        && app.wizard.is_none()
        && !crate::coop_app::requested_client();
    app.choose_folder = options.data_store.map(|store| -> SceneMaker {
        let default_dest = options.paths.map(crate::import_flow::default_destination);
        Box::new(move || {
            let mut offer = ImportOffer::detect(
                Some(
                    "Choose the folder of your Serious Sam 2 install to copy it into the app."
                        .into(),
                ),
                || default_dest.clone(),
            );
            if let Some(offer) = &mut offer {
                offer.quit_label = "Back to Menu";
            }
            WizardScene::for_system(crate::wizard_scene::from_menu(), store.clone(), offer)
        })
    });
    // T12-029: a run with a frame limit is no player's, and a server is updated by whoever runs it.
    if options.smoke_frames.is_none() && !options.dedicated {
        app.look_for_updates();
    }
    // T08-072: whichever way the loop ends (the exiting hook, an error, a panic) a co-op peer is told before the process goes.
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if options.dedicated {
            let level = app.start_level.take();
            return app.make_dedicated(level).and_then(|()| app.serve());
        }
        crate::stopped::listen(app.stop_asked.clone());
        ss2_platform::window::run(&config, &mut app).map_err(|e| e.to_string())
    }));
    app.say_goodbye();
    match ran {
        Ok(result) => result?,
        Err(panic) => std::panic::resume_unwind(panic),
    }
    match app.failure {
        Some(message) => Err(message),
        None => Ok(()),
    }
}

/// The mouse wheel while playing (T09-185), as the original binds it: up is the next weapon
/// ([`SwitchRequest::Next`]), down the previous one ([`SwitchRequest::Previous`]); `None` for no whole notch.
/// `B` and `V` are the original's keys for the same two ([`crate::weapon_keys`]).
fn scroll_switch_request(notches: i32) -> Option<SwitchRequest> {
    match notches.signum() {
        1 => Some(SwitchRequest::Next),
        -1 => Some(SwitchRequest::Previous),
        _ => None,
    }
}

/// T08-162: whether `session` is a guest's of a server: nobody sits in the host's seat.
fn nobody_hosts(session: &PlaySession) -> bool {
    session.is_replica()
        && session
            .team()
            .is_some_and(|team| !team.contains_key(&ss2_game::coop::PlayerSlot::HOST.0))
}

impl App {
    fn new(
        settings: Settings,
        settings_path: Option<PathBuf>,
        screenshot_dir: Option<PathBuf>,
        frames_left: Option<u32>,
        levels: Levels,
    ) -> Self {
        let bindings_path = settings_path
            .as_deref()
            .and_then(Path::parent)
            .map(|dir| dir.join("bindings.toml"));
        let options_path = settings_path.as_deref().map(options::options_file);
        let coop_ux = coop_flow::CoopUx::load(settings_path.as_deref()); // T08-062
        let mut loaded = options::load(&settings, options_path.as_deref());
        let imported = levels
            .vfs()
            .map(controls::import_profile)
            .unwrap_or_default();
        // Not chosen yet: start from the mouse of the original's own options.
        profile_flow::apply_original_mouse(&mut loaded, &imported);
        let install_ramp = levels
            .vfs()
            .map(crate::display_ramp::from_install)
            .unwrap_or_default();
        if !loaded.display_chosen {
            // Not chosen yet: the sliders start from the original's own options.
            loaded.game.display = crate::display_ramp::display_of(&install_ramp);
        }
        let key_defaults = KeyMap::standard().with_profile(&imported.keys);
        let keys = key_defaults.clone().load_over(bindings_path.as_deref());
        let profile_crosshair = CrosshairChoice::from_imported(&imported);
        let hud = HudView::new();
        // T10-193: the command line is for this run; the files keep what they had.
        let on_disk = {
            let file = settings_path.as_deref().map_or_else(
                || Settings::for_platform(ss2_core::settings::PlatformClass::current()),
                Settings::load_from,
            );
            if file == settings {
                crate::on_disk::OnDisk::nothing(&settings)
            } else {
                let file_mode = options::load(&file, options_path.as_deref())
                    .game
                    .video
                    .window_mode;
                crate::on_disk::OnDisk::new(
                    file,
                    settings.clone(),
                    file_mode,
                    loaded.game.video.window_mode,
                )
            }
        };
        let mut app = Self {
            state: AppState::new(settings.clone()),
            menu: Menu::new(settings),
            draw_list: DrawList::default(),
            dev: DevConsole::new(),
            frame_limiter: FrameLimiter::default(),
            screen_rate: ScreenRate::default(),
            screen_wait: ScreenWait::default(),
            scale_input: crate::gpu_scale::ScaleInput::default(),
            loading_screen: LoadingScreen::default(),
            low_memory: Default::default(),
            driver_watch: Default::default(),
            screen_rest: Default::default(),
            stop_asked: Default::default(),
            fight_log: Default::default(),
            menu_view: MenuView::default(),
            level_end: None,
            movie: None,
            movie_after: movies::MovieAfter::Nothing,
            movies_on: false,
            movie_seat: Default::default(),
            chat: Default::default(),
            asks_key: false,
            start_key: entry::StartKey::Off,
            covered: 0,
            boot_movies: false,
            pending_end_movie: None,
            campaign_ending: false,
            campaign_of_host: false,
            entry_movies: false,
            touch_path: settings_path
                .as_deref()
                .and_then(Path::parent)
                .map(|dir| dir.join("touch.toml")),
            touch_menu: ss2_platform::touch_menu::MenuTouch::default(),
            touch_page: ss2_platform::touch_menu::MenuTouch::new(
                ss2_platform::touch_menu::MenuTouchConfig {
                    mouse: false,
                    ..Default::default()
                },
            ),
            page_scroll: touch::PageScroll::default(),
            team_roll: Default::default(),
            keyboard: Default::default(),
            notice: None,
            updates: app_updates::Updates::default(),
            slow_picture: false,
            ppi: std::env::var("SS2_PPI")
                .ok()
                .and_then(|v| v.trim().parse().ok()),
            touch_prefs: TouchPrefs::from(
                settings_path
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .and_then(|dir| std::fs::read_to_string(dir.join("touch.toml")).ok())
                    .as_deref(),
                &|name| std::env::var(name).ok(),
                cfg!(target_os = "android"),
            ),
            touch_controls: None,
            touch_arranged: Default::default(),
            touch_editor: None,
            touch_frame: ss2_ui::hud::HudFrame::default(),
            touch_art: crate::touch_art::TouchArt::default(),
            touch_synthetic: false,
            pad_combo: Default::default(),
            finger_click: false,
            menu_press: None,
            #[cfg(test)]
            test_canvas: None,
            mouse_finger_down: false,
            window_focused: true,
            os_focused: true,
            in_background: false,
            minimised: false,
            hud,
            settings_path,
            screenshot_dir,
            capture_pending: false,
            window: None,
            renderer: None,
            stick: StickNavigator::new(),
            stick_xy: (0.0, 0.0),
            dpad_xy: (0.0, 0.0),
            dpad: StickNavigator::new(),
            menu_wheel: 0.0,
            weapon_wheel: WheelRest::default(),
            page_wheel: WheelRest::default(),
            stick_armed: true,
            menu_keys: std::collections::HashSet::new(),
            clock: Duration::ZERO,
            cursor: Vec2::default(),
            frames_left,
            exit: false,
            failure: None,
            coop: None,
            coop_status: String::new(),
            coop_leave: None,
            coop_done: false,
            coop_screen: None,
            coop_menu_args: None,
            coop_name: None,
            coop_ux, // T08-062
            coop_from_menu: false,
            coop_wait: false,
            coop_lookup: None,
            name_tags: Vec::new(),
            spectating: None,
            scoreboard: Vec::new(),
            levels: Arc::new(levels),
            hot_reload: Default::default(),
            sound: AppAudio::none(),
            phase: None,
            controls: PlayControls::with_keys(keys),
            pad_in_use: false,
            pad_id: None,
            pointer_rest: std::cell::Cell::new(None),
            typing_on_screen: false,
            key_defaults,
            bindings_path,
            crosshair: profile_crosshair.chosen(&loaded.game.crosshair),
            profile_crosshair,
            start_level: None,
            start_chapter: None,
            wizard: None,
            wizard_keys: WizardKeys::new(Box::new(SystemClipboard)),
            choose_folder: None,
            wizard_from_menu: false,
            quality: loaded.game.quality.clone(),
            on_disk,
            unwritten: Unwritten::default(),
            relabel_options: false,
            game: loaded.game,
            options_path,
            quality_chosen: loaded.quality_chosen,
            resolution_chosen: loaded.resolution_chosen,
            install_ramp,
            dynres: DynamicResolution::new(crate::gpu_scale::config(), 1.0)
                .expect("the default dynamic-resolution config and ceiling are valid"),
            pending_carry: None,
            next_missing: None,
            pending_team: Vec::new(),
            autosave_due: false,
            custom_run: false,
            pending_load: None,
            profiles: None,
            profile_screen: None,
            profile_trip: Default::default(),
            slots: None,
            setup: None,
            demo: None,
            slots_picture: None,
            save_dir: None,
            mods_page: mods_flow::ModsPage::default(),
            dedicated: None,
            debug_shots: false,
            combo_weapons: false,
            #[cfg(test)]
            cursor_captured: std::cell::Cell::new(false),
            #[cfg(test)]
            pointer_shown: std::cell::Cell::new(true),
            stats: None,
        };
        app.apply_net_prefs();
        app.load_language();
        app
    }

    /// A new dynamic-resolution controller for the ceiling `self.quality` sets (a fresh one starts at the ceiling).
    fn rebuild_dynamic_resolution(&mut self) {
        self.dynres = DynamicResolution::new(crate::gpu_scale::config(), self.quality.render_scale)
            .unwrap_or_else(|_| {
                DynamicResolution::new(crate::gpu_scale::config(), 1.0)
                    .expect("the default config and a ceiling of 1.0 are always valid")
            });
    }

    /// Keep this frame's stage times if it was one of play from start to end, and log the report when one is due.
    fn end_stats_frame(&mut self, was_playing: bool, redraw: Duration, frame: Duration) {
        let counted = was_playing && self.is_playing();
        let reads = crate::frame_reads::take();
        let made = ss2_render::made::take();
        let Some(stats) = self.stats.as_mut() else {
            return;
        };
        if !counted {
            stats.discard_frame();
            return;
        }
        stats.record_reads(reads);
        stats.record_made(made);
        stats.record_redraw(redraw);
        stats.record(Stage::Frame, frame);
        if let Some(line) = stats.slow_frame(Instant::now()) {
            tracing::info!("{line}");
        }
        stats.end_frame();
        if let Some(line) = stats.summary_line_if_due() {
            match self.renderer.as_ref() {
                Some(r) => tracing::info!(
                    "{line}; render scale {:.2}, {}x MSAA{}",
                    r.render_scale(),
                    r.msaa(),
                    if r.fxaa() { ", FXAA" } else { "" }
                ),
                None => tracing::info!("{line}"),
            }
        }
        if let Some(report) = stats.report_if_due() {
            tracing::info!("frame stats: {report}");
            if let Some(times) = self.renderer.as_ref().and_then(|r| r.gpu_pass_times()) {
                let passes: Vec<String> = times
                    .iter()
                    .map(|p| match p.ms {
                        Some(ms) => format!("{} {ms:.2}", p.name),
                        None => format!("{} ?", p.name),
                    })
                    .collect();
                tracing::info!(
                    "frame stats: gpu ms of the last frame: {}",
                    passes.join(", ")
                );
            }
        }
    }

    /// T08-072: tells the co-op peers this program is leaving (a host: it stops; a client: it frees its seat). Idempotent;
    /// called from every exit path (the loop's exiting hook, after the loop, a panic) before the process ends. Single
    /// player has no `CoopApp`: nothing happens.
    pub(crate) fn say_goodbye(&mut self) {
        if let Some(coop) = self.coop.as_mut() {
            coop.leave();
        }
    }

    fn control(&self) -> AppControl {
        if self.exit {
            AppControl::Exit
        } else {
            AppControl::Continue
        }
    }

    fn canvas(&self) -> Option<Canvas> {
        #[cfg(test)]
        if self.test_canvas.is_some() {
            return self.test_canvas;
        }
        let (w, h) = self.window.as_ref()?.size();
        crate::window_canvas(w, h)
    }

    fn pointer(&mut self, make: fn(Vec2) -> UiInput) {
        if let Some(canvas) = self.canvas() {
            let p = canvas.to_canvas(self.cursor);
            self.dispatch(make(p));
        }
    }

    /// The left button over the menus. A mouse clicks a button of the menu as it goes down, as the original's does,
    /// and what the screen that follows has under the resting pointer takes the focus. A finger acts when lifted (it
    /// may be scrolling), and so do the lists and the options, where a press can begin a drag.
    fn left_button(&mut self, pressed: bool) {
        if self.finger_click {
            let make: fn(Vec2) -> UiInput = if pressed {
                UiInput::PointerPressed
            } else {
                UiInput::PointerReleased
            };
            self.pointer(make);
            return;
        }
        if pressed {
            self.pointer(UiInput::PointerPressed);
            let clicks = self.press_clicks();
            self.menu_press = Some(clicks);
            if !clicks {
                return;
            }
        } else {
            match self.menu_press.take() {
                Some(true) => return,
                Some(false) => {}
                // Not a click: the pointer's place says nothing about the focus.
                None => {
                    self.pointer(UiInput::PointerReleased);
                    return;
                }
            }
        }
        self.pointer(UiInput::PointerReleased);
        self.pointer(UiInput::PointerMoved);
    }

    /// Whether the press just taken is on a button of the menu, which it clicks at once.
    fn press_clicks(&self) -> bool {
        matches!(self.menu_place(), Some(Place::Menu(..)))
            && self.coop_screen.is_none()
            && self.demo.is_none()
            && self.movie.is_none()
            && self
                .canvas()
                .is_some_and(|c| self.menu.press_activates(c.to_canvas(self.cursor)))
    }

    /// Whether the open console holds the world: in a game of one's own, not in a network one.
    fn console_holds_the_world(&self) -> bool {
        self.dev.is_open() && self.coop.is_none()
    }

    fn is_playing(&self) -> bool {
        self.state.scene == Scene::Playing
            && self.level_end.is_none()
            && self.movie.is_none()
            && matches!(self.phase, Some(Phase::Playing(_)))
    }

    fn capture_cursor(&self, captured: bool) {
        // With the touch controls on the cursor stays free: the mouse is a finger then. It does as well until the
        // player starts the level.
        let waits = self.entering() && self.start_key != entry::StartKey::Off;
        if captured && (self.touch_prefs.enabled || waits) {
            return;
        }
        self.pointer_rest.set(None);
        #[cfg(test)]
        self.cursor_captured.set(captured);
        if let Some(w) = &self.window
            && let Err(e) = w.set_cursor_captured(captured)
        {
            tracing::debug!("cursor capture {captured}: {e}");
        }
    }

    /// T10-007b: what the developer console asked for (`map`, `quit`).
    fn run_console_requests(&mut self) {
        for request in self.dev.take_requests() {
            match request {
                ConsoleRequest::Quit => self.exit = true,
                ConsoleRequest::Players => self.print_players(), // T08-062
                ConsoleRequest::Inspect => self.print_inspect(),
                ConsoleRequest::Kick(slot) => {
                    let (text, kind) = match &mut self.coop {
                        Some(coop) if !coop.is_client() => match coop.kick(slot) {
                            Some(name) => (format!("{name} was thrown out"), LineKind::Output),
                            None => (format!("nobody sits in slot {slot}"), LineKind::Error),
                        },
                        _ => (
                            "only the host of a co-op game can do that".to_owned(),
                            LineKind::Error,
                        ),
                    };
                    self.dev.print(text, kind);
                }
                ConsoleRequest::Play(path) => self.console_play(&path), // T06-025
                ConsoleRequest::SoundInfo => self.print_sound_info(),
                ConsoleRequest::Map(id) => {
                    let known = self
                        .levels
                        .entries()
                        .into_iter()
                        .find(|entry| entry.id.eq_ignore_ascii_case(&id));
                    match known {
                        Some(entry) => {
                            self.dev
                                .print(format!("starting {}", entry.id), LineKind::Output);
                            self.start_level = Some(entry.id);
                        }
                        None => self
                            .dev
                            .print(format!("no level with the id {id}"), LineKind::Error),
                    }
                }
            }
        }
    }

    /// The app is in the co-op game `coop` from now on. T08-113: what was said in the one before, a line half typed there
    /// and who played in it (all of them would have "left" this one) are not of it.
    fn enter_coop(&mut self, mut coop: crate::coop_app::CoopApp) {
        coop.set_look(self.coop_ux.prefs.character.as_deref());
        self.chat = Default::default();
        self.team_roll = Default::default();
        // Its movies are counted from the start (T08-172).
        self.movie_seat = Default::default();
        self.coop = Some(coop);
    }

    /// T08-049: a co-op client connects before it has a level; the screen says so until the host announces its level.
    pub(crate) fn begin_coop_wait(&mut self, args: &crate::coop_runtime::CoopArgs) {
        // T08-145: the name of a host is looked up on a thread, so that a slow resolver does not stop the window. The screen says
        // "Connecting to ..." and can be cancelled meanwhile; the connection starts when the address is known.
        if let crate::coop_runtime::CoopRole::Client { addr } = &args.role
            && crate::coop_resolve::needs_lookup(addr)
        {
            self.entry_movies = false;
            self.stop_movies();
            self.coop = None;
            self.coop_lookup = Some(PendingJoin {
                args: args.clone(),
                lookup: crate::coop_resolve::Lookup::start(addr),
            });
            self.coop_wait = true;
            self.phase = None;
            self.state.scene = Scene::Playing;
            return;
        }
        match crate::coop_app::CoopApp::start(args, "") {
            Ok(coop) => self.enter_waiting(coop),
            // T08-062: a join typed in the menu goes back to the form with the reason in words.
            Err(e) => {
                if !self.join_ended(&e) {
                    self.failure = Some(e);
                }
            }
        }
    }

    /// A co-op client's connection is open: the screen waits for the host's level.
    fn enter_waiting(&mut self, coop: crate::coop_app::CoopApp) {
        self.entry_movies = false;
        self.stop_movies();
        self.enter_coop(coop);
        self.coop_wait = true;
        self.phase = None;
        self.state.scene = Scene::Playing;
    }

    /// T08-145: the lookup of the host's name has an answer, or has not: the connection starts with the address, or the player goes
    /// back to the Join form with a sentence that says what is wrong.
    fn coop_lookup_step(&mut self) {
        let Some(pending) = &self.coop_lookup else {
            return;
        };
        let Some(answer) = pending.lookup.poll() else {
            return;
        };
        let Some(PendingJoin { args, .. }) = self.coop_lookup.take() else {
            return;
        };
        let failed = match answer {
            Ok(remote) => match crate::coop_app::CoopApp::start_at(&args, "", Some(remote)) {
                Ok(coop) => {
                    tracing::info!(%remote, "co-op: the host's name is found, connecting");
                    self.enter_waiting(coop);
                    return;
                }
                Err(e) => e,
            },
            Err(text) => text,
        };
        // A join from the form goes back to it with the reason; one the flags asked for ends the program with it.
        if !self.coop_ux.joined {
            self.failure = Some(failed.clone());
        }
        self.coop_leave = Some(failed);
    }

    /// What the co-op connection has to say on the screen: while a host's name is looked up, that; else the connection's own banner.
    fn coop_banner(&self) -> Option<(String, bool)> {
        if let Some(pending) = &self.coop_lookup {
            return Some((format!("Connecting to {}...", pending.lookup.addr()), true));
        }
        self.coop
            .as_ref()
            .and_then(crate::coop_app::CoopApp::banner)
            // T08-154: the statistics say themselves that the host is waited for; nothing goes over them for it.
            .filter(|(text, _)| {
                self.level_end.is_none() || text != crate::coop_app::WAITING_FOR_HOST
            })
    }

    /// T08-145: the banner for a game that is up behind a menu (the pause menu, which a phone opens by itself when it loses the
    /// focus): said in the player's language; `None` when no game is, or nothing is wrong.
    fn menu_banner(&self) -> Option<String> {
        if !matches!(self.phase, Some(Phase::Playing(_)))
            || !self
                .coop
                .as_ref()
                .is_some_and(crate::coop_app::CoopApp::is_client)
        {
            return None;
        }
        let (text, _) = self.coop_banner()?;
        Some(ss2_ui::own_text::say(self.hud.strings(), &text).into_owned())
    }

    /// T08-049: one frame of waiting for the host's level (the connection is kept up; the level loads when named).
    fn coop_wait_step(&mut self) {
        if self.coop_lookup.is_some() {
            self.coop_lookup_step();
            return;
        }
        let Some(coop) = &mut self.coop else {
            self.coop_wait = false;
            return;
        };
        coop.idle();
        if let Some(reason) = coop.ended() {
            self.coop_leave = Some(reason);
            self.coop_wait = false;
        } else if let Some(level) = coop.level_to_follow() {
            self.coop_wait = false;
            tracing::info!(%level, "co-op: the host named the level");
            self.start_loading(&level);
        }
    }

    fn start_loading(&mut self, id: &str) {
        self.entry_movies = false;
        self.stop_movies();
        // T08-159: a line that was open as the level ended took the keys of the next one.
        self.chat.close();
        // T02-049: another game in the level he is in goes on from what is there of it.
        let again = self.begins_again(id);
        self.sound.end_level(again);
        self.stop_statistics_loop();
        self.level_end = None;
        self.pending_load = None;
        self.autosave_due = false;
        self.close_slots();
        self.forget_profile_pages();
        self.setup = None;
        self.stop_demo();
        self.state.scene = Scene::Playing;
        self.levels.set_crumbs_level(self.game.video.crumbs);
        let played = if again { self.end_for_another() } else { None };
        let (levels, difficulty) = (self.levels.clone(), self.game.gameplay.difficulty);
        self.phase = Some(Phase::Loading(match played {
            Some((played, kept)) => {
                let mut loading = Loading::start_again(levels, id, difficulty, played, kept);
                if self.renderer.is_some() {
                    loading.show_for(again::SHOWN_AT_LEAST);
                }
                loading
            }
            None => Loading::start(levels, id, difficulty),
        }));
    }

    /// A level that is not coming takes what was carried to it along (T09-855): another one must not start with it.
    fn drop_pending_carry(&mut self) {
        self.pending_carry = None;
        self.pending_team.clear();
    }

    /// T10-164: the profile's last level, which the level list opens on. A co-op level is not the profile's own.
    fn keep_last_level(&mut self, id: &str) {
        if self.coop.is_some() || self.game.last_level == id {
            return;
        }
        self.game.last_level = id.to_string();
        self.save_options_file();
    }

    /// The level is loaded: the game in it begins. `kept` is what is there of it from the game before, when that was in
    /// the same level (T02-049).
    fn enter_play(
        &mut self,
        level: LoadedLevel,
        level_id: String,
        name: String,
        kept: Option<Box<again::Kept>>,
    ) {
        let LoadedLevel {
            scene,
            textures,
            physics,
            wld_bytes,
            prepared,
        } = level;
        // Where the time of entering a level goes, as the end of each step in ms since the call began.
        let entered = std::time::Instant::now();
        let mut laps: Vec<(&'static str, u128)> = Vec::new();
        let mut lap = |name: &'static str| laps.push((name, entered.elapsed().as_millis()));
        self.controls.release_all();
        self.hud.reset();
        let again::Kept {
            textures: kept_textures,
            uploaded,
            anti_aliasing,
            world,
            read,
            sounds: sounds_before,
            mut weapon_cache,
            viewmodels,
            puppet_cache,
            item_cache,
            door_cache,
            projectile_models,
            mut debris,
        } = kept.map_or_else(again::Kept::nothing, |kept| *kept);
        let textures = if textures.is_empty() {
            kept_textures
        } else {
            textures
        };
        // T09-039: which overlays are on is `r_debug`'s (the gameplay one unless switched off).
        let mut debug_draw = DebugDraw::new(16_384, 128);
        debug_draw.overlays_mut().set(DebugCategory::Gameplay, true);
        // T07-091: the loading thread has usually made the session and its effects already.
        let mut state_changed = false;
        let (mut session, ready_particles) = match prepared {
            Some(prepared) => (prepared.session, prepared.particles),
            None => (
                crate::play::build_session(
                    scene,
                    physics,
                    &wld_bytes,
                    None,
                    self.levels.vfs(),
                    &level_id,
                    self.game.gameplay.difficulty,
                ),
                None,
            ),
        };
        lap("session");
        // T10-020b: a death waits for the fire key.
        session.set_respawn_on_fire(true);
        if !wld_bytes.is_empty() {
            // T09-020g: `--chapter NAME` starts the first level at that chapter.
            if let Some(chapter) = self.start_chapter.take() {
                // The effects are those of the chapter's level state.
                state_changed = true;
                start_at_chapter(&mut session, &chapter);
            }
            // T09-025b: `PlaySession::new` already called `respawn()` once, before any
            // `CChapterInfoEntity` existed to read from; this one reads the level's own.
            session.respawn();
        }
        // T09-202: the chapter the level starts at gives the weapons, ammunition, health, armour
        // and held weapon, raised by what was carried from the level before. A level without one
        // (the test room) has the default weapons and the Colt up.
        let carried = self.pending_carry.take();
        let mut team = std::mem::take(&mut self.pending_team);
        // T09-809: the ammunition a chapter gives follows the enemy multiplier, so the rules first.
        self.set_session_rules(&mut session);
        // T09-933: and the players who come along, who take their seats only below.
        let guests = self.coop.as_ref().map_or(0, |coop| coop.guests());
        if guests > 0 {
            session.set_player_count(u8::try_from(guests + 1).unwrap_or(1));
        }
        let multiplier = session.enemy_multiplier();
        let chapter = session.gameplay().chapter_start();
        let mut start = chapter
            .cloned()
            .unwrap_or_default()
            .for_enemies(multiplier)
            .level_start(carried.as_ref());
        // T09-834: a level started on its own at a later chapter has the earlier weapons too.
        if let Some(own) = session.join_inventory().filter(|_| carried.is_none()) {
            start = own;
        }
        if chapter.is_none() && start.preferred_weapon.is_none() {
            start.preferred_weapon = Some(viewmodel::DEFAULT_WEAPON.to_string());
        }
        session.raise_vitals_floor(start.health as f32, start.armor as f32);
        let combo_weapons = combo_option(self.combo_weapons, &self.state.settings);
        // T08-004: nobody plays on a server: it has no weapons of its own.
        let armed_from = self.levels.vfs().filter(|_| self.dedicated.is_none());
        let mut weapons = armed_from.map(|vfs| {
            let mut weapons = chapter_start::armed(
                &start,
                viewmodel::DEFAULT_WEAPON,
                AutoChangeWeapon::OnlyIfStronger,
                &mut weapon_cache,
                vfs,
            );
            weapons.set_combo_weapons(combo_weapons);
            weapons
        });
        // Before any switch sets a cap: more enemies mean larger ones (T09-809).
        if let Some(weapons) = &mut weapons {
            session.sync_weapon_rules(weapons);
        }
        if weapons.is_some() {
            tracing::info!(
                health = start.health,
                armor = start.armor,
                weapons = ?start.weapons.keys().collect::<Vec<_>>(),
                ammo = ?start.ammo,
                held = ?weapons.as_ref().and_then(PlayerWeapons::current),
                "level start inventory"
            );
        }
        // T10-045: a saved game is laid over the level as it has just started.
        let saved = self
            .pending_load
            .take()
            .filter(|(save, _)| save.info.level_id == level_id);
        let resumed = saved.is_some();
        if resumed {
            // As with a chapter: they are those of the state the save leaves.
            state_changed = true;
        }
        if let Some((mut save, state)) = saved {
            team = std::mem::take(&mut save.info.team);
            let pieces = std::mem::take(&mut save.info.debris);
            let spoken = std::mem::take(&mut save.info.spoken);
            match saves::apply_save(save, state, &mut session, &mut weapons, combo_weapons) {
                Ok(()) => {
                    // T09-583: the levels after this one are loaded at the saved game's difficulty.
                    self.game.gameplay.difficulty = session.game_mode().rules().difficulty();
                    let said =
                        ss2_ui::own_text::say(self.hud.strings(), "Game loaded").into_owned();
                    self.hud.note(&said, 2.0);
                    debris.restore(pieces, self.game.video.max_debris);
                    // T09-875: the rest of a conversation is said again.
                    session.gameplay_mut().say_again(spoken);
                }
                Err(e) => {
                    tracing::warn!("cannot load the saved game: {e}");
                    let text = format!("Cannot load: {e}");
                    let said = ss2_ui::own_text::say(self.hud.strings(), &text).into_owned();
                    self.hud.note(&said, 4.0);
                }
            }
        }
        let seat_weapons = if resumed {
            crate::seat_weapons::SeatWeapons::of_a_save(team, session.gameplay().current_chapter())
        } else {
            crate::seat_weapons::SeatWeapons::with_team(team)
        };
        // T10-012b: the Game page's rules (lives, rocket jumping, enemy multipliers, ...).
        self.set_session_rules(&mut session);
        // T10-151: a session is made with the lives of the default rules; a new game has those of these.
        if !resumed {
            session.game_mode_mut().continue_after_game_over();
        }
        // T10-130: the options' "Enable sprinting" (a saved game's own rules do not decide it).
        session
            .game_mode_mut()
            .rules_mut()
            .set_sprint_enabled(self.game.gameplay.sprinting);
        // T09-224: the options' "Prefers third person view" is the view a level starts with.
        // A load boots nobody: it keeps the view it was saved in.
        if !resumed {
            session.set_third_person(self.game.gameplay.prefers_third_person);
        }
        // T06-024: the level's sound entities and the weapon's sounds, registered with the audio (the loads run in the background; a moment is
        // given them here so that the first sound of the level is not lost to a file still being read).
        let sounds = self.sound.begin_level(
            &session,
            self.levels.vfs(),
            weapons.as_ref().and_then(PlayerWeapons::current),
            sounds_before,
        );
        // T04-013: the level's effect entities and their `.pfx` files, read once here, with those of its fights
        // (T04-054).
        lap("sounds");
        let particles = match (ready_particles, self.levels.vfs()) {
            (Some(ready), Some(vfs)) if state_changed => {
                Some(ready.begun_anew(session.scene(), session.gameplay(), vfs))
            }
            (None, Some(vfs)) => {
                let mut particles = LevelParticles::load(session.gameplay(), vfs);
                particles.load_fight(session.scene(), session.gameplay(), vfs);
                Some(particles)
            }
            (ready, _) => ready,
        };
        lap("particles");
        // T04-091: the muzzle effects have their own particle systems, which take the install's particle amount too.
        let particle_bias = self
            .levels
            .vfs()
            .map_or(1.0, crate::level_session::particle_bias);
        let muzzle = || {
            let mut muzzle = Muzzle::default();
            muzzle.set_particle_bias(particle_bias);
            muzzle
        };
        // T08-040: `--host` / `--connect` open their socket as the first level starts. T08-049: later levels keep the
        // connection: the host seats the players again and announces the level, a client follows the announcement.
        let menu_args = self.coop_menu_args.take();
        if self.coop.is_none()
            && (menu_args.is_some() || !self.coop_done)
            && let Some(args) = menu_args.as_ref().or(crate::coop_app::requested())
        {
            match crate::coop_app::CoopApp::start(args, &level_id) {
                Ok(coop) => self.enter_coop(coop),
                Err(e) => {
                    tracing::error!("{e}");
                    self.failure = Some(e);
                    // T08-162: a server nobody can reach is of no use, and who runs it has to learn of it.
                    self.exit |= self.dedicated.is_some();
                }
            }
        }
        if self.dedicated.is_some()
            && let Some(vfs) = self.levels.vfs()
        {
            // The doors are drawn nowhere here, and are as solid as a drawn one's.
            door_render::make_solid(vfs, session.gameplay_mut());
        }
        if let Some(coop) = &mut self.coop {
            coop.level_started(&mut session, &level_id);
        } else {
            self.plain_title();
            // T09-783: in single player too, the character chosen on the page of characters is worn (the body seen from
            // behind, the voice).
            if let Some(look) = self.coop_ux.prefs.character.as_deref() {
                session.set_player_look(session.local_player(), look);
            }
        }
        // T10-164: here, after the co-op game of a hosted level has been made.
        self.keep_last_level(&level_id);
        let static_casters = crate::blob_shadow::static_casters(session.scene());
        let mut vis_things = VisThings::new(session.scene().vis_things.clone());
        if let Some(level) = session.level_world() {
            vis_things.set_level_places(level);
        }
        self.forget_dropped_input();
        tracing::info!(?laps, level = %level_id, "level entered on the main thread (ms since the call began)");
        self.phase = Some(Phase::Playing(Box::new(Playing {
            session,
            sounds,
            name,
            level_id,
            textures,
            again: world.is_some(),
            // Without the draws kept with it, the renderer's world is of no use.
            uploaded: uploaded.filter(|_| world.is_some()),
            anti_aliasing,
            levels: self.levels.clone(),
            entry: None,
            read,
            world,
            animation_time: 0.0,
            weapons,
            weapon_cache,
            seat_weapons,
            ammo_quiet: 1.0,
            viewmodel: None,
            viewmodel_loaded_for: None,
            left_viewmodel: None,
            left_loaded_for: None,
            viewmodels,
            late_steps: LateSteps::default(),
            first_use: self
                .levels
                .vfs()
                .map_or_else(Numbers::default, Numbers::read),
            left_muzzle: muzzle(),
            sniper_zoom: None,
            bomb_glare: None,
            team_out: false,
            seen_dead: false,
            seen_over: false,
            said: Default::default(),
            team_notes: Default::default(),
            ping_marks: Default::default(),
            debug_draw,
            puppet_cache,
            puppet_draws: PuppetDraws::default(),
            puppet_alive_at_build: None,
            item_cache,
            item_batches: Arc::default(),
            item_draws: ItemDraws::default(),
            item_count_at_build: None,
            door_cache,
            door_batches: Vec::new(),
            door_draws: DoorDraws::default(),
            door_built: false,
            vis_things,
            script_draw: ScriptDraw::default(),
            pose_memo: PoseMemo::default(),
            cutscene: CutsceneView::default(),
            cutscene_lock: Default::default(),
            skip_hint: Default::default(),
            hud_state: HudState::default(),
            exit_taken: false,
            the_end: 0.0,
            particles,
            projectile_models,
            diamond_glow: Default::default(),
            muzzle: muzzle(),
            particles_clock: 0.0,
            debris,
            tracers: Default::default(),
            blob_shadows: Default::default(),
            static_casters,
            debris_clock: 0.0,
            player_body: puppet_render::PlayerBody::default(),
            seat_bodies: Default::default(),
        })));
        // T10-045: the original saves as a level starts.
        if !resumed {
            self.autosave();
        }
        // T10-046: the player starts it with a key; nobody else waits for them, and a loaded game goes straight on.
        self.start_key = if self.asks_key && !resumed && self.coop.is_none() {
            entry::StartKey::Wanted
        } else {
            entry::StartKey::Off
        };
        // The loading screen's arrows are clicked while it waits.
        self.capture_cursor(self.start_key == entry::StartKey::Off);
        if resumed {
            self.entry_movies = false;
        }
        if self.start_key == entry::StartKey::Off {
            self.play_entry_movies();
        }
    }

    /// The level is left for `next` (`None`: the campaign's end): its record is kept (T10-155) and then, with a
    /// level to come, what is carried there is taken and the next level autosaved (T09-578). The record comes
    /// first: the autosave's totals count it.
    fn leave_level(&mut self, next: Option<&str>) {
        let Some(Phase::Playing(playing)) = &self.phase else {
            return;
        };
        // A client's own records are of its own games (T10-155).
        let client = self.coop.as_ref().is_some_and(|c| c.is_client());
        if let Some(dir) = self.save_dir.as_ref().filter(|_| !client) {
            let level = playing
                .session
                .level_statistics(self.levels.par_seconds(&playing.level_id));
            let bonuses = level.bonuses();
            let finished = SaveTotals {
                seconds: level.playing_seconds,
                score: level.score.saturating_add(i64::from(
                    bonuses.difficulty
                        + bonuses.kills
                        + bonuses.secrets
                        + bonuses.lives
                        + bonuses.time,
                )),
            };
            crate::write_trouble::report(
                crate::write_trouble::Kind::Records,
                dir,
                LevelRecords::finish(dir, &playing.level_id, finished),
            );
        }
        let Some(id) = next else {
            return;
        };
        let carry = carry_from_playing(playing);
        self.pending_carry = Some(carry.clone());
        // T08-022c: the others keep what they hold too.
        self.pending_team = playing.seat_weapons.team();
        // T10-077: a client's own campaign is not where the host's game is.
        if !client {
            self.autosave_next_level(id, carry);
        }
    }

    /// T10-020b: put the statistics of the level being played on screen.
    fn show_statistics(&mut self, next: Option<String>) {
        let Some(Phase::Playing(playing)) = &self.phase else {
            return;
        };
        let par = self.levels.par_seconds(&playing.level_id);
        self.level_end = Some(LevelEnd::new(&playing.session, par, next));
        self.sound.load_statistics_sounds();
        self.controls.release_all();
        self.capture_cursor(false);
    }

    /// "Continue" on the statistics: the next level loads, or the game goes on where there is none.
    fn leave_statistics(&mut self) {
        // T10-077: a client does not go on alone: the host starts the next level and this client follows it.
        if self.is_coop_client()
            && let Some(end) = self.level_end.as_mut().filter(|end| end.next.is_some())
        {
            if end.screen.waiting() {
                self.coop_leave = Some(LEFT_COOP.to_owned());
            } else {
                end.screen.wait_for_host();
            }
            return;
        }
        self.stop_statistics_loop();
        match self.level_end.take().and_then(|end| end.next) {
            Some(id) => {
                let movies = self.movies_of_level(&id);
                self.show_to_the_team(
                    crate::coop_showing::What::Entry,
                    &[&movies.episode, &movies.intro],
                );
                self.start_loading(&id);
                // The next level of the campaign: its episode and intro movies play once it is in.
                self.entry_movies = true;
            }
            // T09-269: the campaign's end: the ending movie, then the main menu.
            None if self.campaign_ending => {
                self.next_missing = None;
                self.play_pending_end_movie();
            }
            // T09-913: the exit leads to a level this game does not have: the game does not stand in the exit's room, with
            // no way on. A game of one's own goes back to the main menu (where "Continue" has the automatic save of this
            // level's start), a co-op host's players keep to their world and are told.
            None => match self.next_missing.take() {
                Some(name) => {
                    let note = format!("The next level ({name}) is not installed.");
                    if self.coop.is_none() {
                        self.back_to_the_main_menu(Some(&note));
                    } else {
                        self.note(&note);
                        self.capture_cursor(true);
                    }
                }
                None => self.capture_cursor(true),
            },
        }
    }

    /// The level is over (T09-025b): its record, what the player carries on, then the outro movie and the statistics.
    fn finish_level(&mut self, over: LevelOver) {
        let LevelOver {
            next,
            missing,
            end_movie,
        } = over;
        // T08-158: a guest may be told of the end and of the next level in one frame (his machine stood for a moment).
        if let Some(coop) = &mut self.coop {
            coop.not_followed_yet();
        }
        self.leave_level(next.as_deref());
        // T09-926: the campaign is won now, not when its last film is over: who closes the game in between, or whose phone
        // does, is not put back before the last fight.
        if end_movie.is_some()
            && !self.custom_run
            && !self.is_coop_client()
            && let Some(Phase::Playing(playing)) = &self.phase
        {
            crate::save_writer::flush();
            self.mark_campaign_end(&playing.level_id);
        }
        self.next_missing = missing;
        // The level's outro movie, then its statistics (and then the ending movie at the campaign's end).
        self.level_over(next, end_movie);
    }

    /// Whether the level being loaded is one a campaign goes on to, with what the player carries and an automatic save of
    /// its start (T09-912): a level of the campaign's own, played alone.
    fn loads_the_campaigns_next_level(&self) -> bool {
        self.pending_carry.is_some() && !self.custom_run && self.coop.is_none()
    }

    /// Leave for the main menu, where "Continue" offers the automatic save; `note` goes over the list of saves there, as the
    /// reason of "Continue" does when it fails (T09-913).
    fn back_to_the_main_menu(&mut self, note: Option<&str>) {
        self.leave_game();
        self.state.scene = Scene::Menu;
        self.menu.open_main();
        if let Some(note) = note {
            self.open_slots(SlotMode::Load);
            if let Some(screen) = &mut self.slots {
                screen.set_message(note);
            }
        }
    }

    /// Whether the loading screen of a level that is being read is up.
    fn level_loads(&self) -> bool {
        self.state.scene == Scene::Playing
            && self.level_end.is_none()
            && matches!(self.phase, Some(Phase::Loading(_)))
    }

    /// Whether the statistics are up and wait for the host of the co-op game to go on.
    fn waits_for_host(&self) -> bool {
        (self.level_end.as_ref()).is_some_and(|end| end.screen.waiting())
    }

    /// Whether this is a co-op game somebody else hosts.
    pub(crate) fn is_coop_client(&self) -> bool {
        self.coop.as_ref().is_some_and(|c| c.is_client())
    }

    /// Stop the statistics' counting loop, if it plays.
    fn stop_statistics_loop(&mut self) {
        if let Some(voice) = self
            .level_end
            .as_mut()
            .and_then(|end| end.loop_voice.take())
        {
            self.sound.stop_statistics_sound(voice);
        }
    }

    /// The focus the game acts on: the window has it and the app is not in the background. A lost focus silences the
    /// sound (the voices keep their places, T06-024) until it is back, at once and not at the next frame (a
    /// backgrounded app draws none), and lets go of the held keys.
    fn apply_focus(&mut self) {
        let focused = self.os_focused && !self.in_background;
        self.sound.set_focus(focused);
        self.window_focused = focused;
        self.driver_watch.set_in_use(focused);
        // T03-155: these play on the interface's bus, which a lost focus leaves alone.
        self.movie_follows_focus();
        if !focused {
            self.stop_statistics_loop();
            self.controls.release_all();
            self.drop_held_scope();
            self.release_touch();
            self.release_play_touch();
            // T09-855: the release that follows a lost focus clicks nothing: the press is taken back.
            self.dispatch(UiInput::PointerReleased(ss2_ui::Vec2 {
                x: -1.0e5,
                y: -1.0e5,
            }));
        }
    }

    /// Open the pause menu when a level is being played (a loss of the focus or the background must not leave the player
    /// to be shot at).
    fn pause_if_playing(&mut self) {
        if self.is_playing() {
            self.pause();
        }
    }

    /// T08-177: whether this player is on a server, where what a host decides is a vote of the players.
    fn is_on_a_server(&self) -> bool {
        matches!(&self.phase, Some(Phase::Playing(p)) if nobody_hosts(&p.session))
    }

    fn pause(&mut self) {
        self.hud.close_netricsa();
        self.state.scene = Scene::Menu;
        // T10-044: with no lives left the way on is the game-over screen's, not the pause menu's.
        // T09-775: a co-op client's team is over when the host says so; what follows is the host's to choose.
        let client = self.coop.as_ref().is_some_and(|c| c.is_client());
        // T08-073: the menu's questions go by the co-op role.
        self.menu.set_coop_role(match &self.coop {
            Some(c) if c.is_client() => ss2_ui::CoopRole::Client,
            Some(_) => ss2_ui::CoopRole::Host,
            None => ss2_ui::CoopRole::None,
        });
        self.menu.set_votes(self.is_on_a_server());
        let levels = matches!(&self.phase, Some(Phase::Playing(p)) if p.session.level_votes());
        self.menu.set_level_votes(levels);
        match &self.phase {
            Some(Phase::Playing(p)) if !client && p.session.game_over() => {
                let frozen = p.session.game_mode().frozen_at().is_some();
                self.menu.set_score_frozen(frozen);
                self.menu.open_game_over();
            }
            _ => self.menu.open_pause(),
        }
        self.controls.release_all();
        self.drop_held_scope();
        self.release_play_touch();
        self.menu_keys.clear();
        self.stick_armed = false;
        self.capture_cursor(false);
    }

    /// T09-855: a player who holds the scope (T10-010b) loses it when the game is held: the button's release is not
    /// heard under a menu, the console or Netricsa, nor (T09-953) by a window without the focus, the chat's line or a movie.
    fn drop_held_scope(&mut self) {
        if let Some(Phase::Playing(playing)) = &mut self.phase {
            let_go_of_scope(&mut playing.sniper_zoom, self.game.accessibility.scope);
        }
    }

    /// The window's own title again, not what the last co-op game said there (T08-114).
    fn plain_title(&self) {
        if let Some(window) = &self.window {
            window.set_title("SS2RS");
        }
    }

    fn leave_game(&mut self) {
        // T08-073: a co-op game (from the screen or the flags) ends with the visit to the menu; dropping the `CoopApp`
        // says goodbye (a host: stopping; a client: leaving).
        if std::mem::take(&mut self.coop_from_menu) || self.coop.is_some() {
            self.coop = None;
            self.coop_done = true;
            self.coop_wait = false;
            self.coop_status.clear();
        }
        // T08-145: a name that is still being looked up is not looked for any more (its answer is dropped).
        self.coop_lookup = None;
        // T08-114: a game to host whose first level was backed out of or could not be read: the next game is not it.
        self.coop_menu_args = None;
        self.plain_title();
        self.stop_demo();
        self.stop_movies();
        self.hud.close_netricsa();
        self.sound.end_level(false);
        self.stop_statistics_loop();
        self.level_end = None;
        self.pending_load = None;
        self.pending_carry = None;
        self.next_missing = None;
        self.pending_team.clear();
        self.autosave_due = false;
        self.custom_run = false;
        self.close_slots();
        self.forget_profile_pages();
        self.phase = None;
        self.refresh_continue();
        self.controls.release_all();
        self.capture_cursor(false);
        if let Some(r) = self.renderer.as_mut() {
            r.clear_world();
        }
    }

    /// Where the menus stand, `None` when none is up.
    fn menu_place(&self) -> Option<Place> {
        if self.wizard.is_some() || self.level_end.is_some() {
            return None;
        }
        if let Some(profiles) = &self.profile_screen {
            return Some(Place::Profiles(profiles.focus()));
        }
        if let Some(slots) = &self.slots {
            return Some(Place::Slots(slots.focus()));
        }
        if let Some(setup) = &self.setup {
            return Some(Place::Slots(setup.screen.focus()));
        }
        match (self.state.scene, &self.phase) {
            (Scene::Menu, _) => {
                // The buttons of an open question count as rows past the screen's own.
                let focus = (self.menu.question_focus())
                    .map(|yes| 100 + usize::from(yes))
                    .or(self.menu.focused());
                Some(Place::Menu(self.menu.screen(), focus))
            }
            (Scene::Playing, Some(Phase::Picking(picker))) => {
                Some(Place::Levels(picker.focused().map(str::to_string)))
            }
            _ => None,
        }
    }

    /// "New Game" with a difficulty chosen: keep it and load the campaign's first level.
    fn new_campaign(&mut self, difficulty: u8) {
        if let Some(chosen) = Difficulty::ALL.get(usize::from(difficulty)) {
            self.game.gameplay.difficulty = *chosen;
            self.keep_gameplay_options();
        }
        self.start_campaign();
    }

    /// Keep the gameplay options chosen before a game: in the settings in force and in the files.
    fn keep_gameplay_options(&mut self) {
        let mut core = self.state.settings.clone();
        self.game.write_core(&mut core);
        let mut effects = self.state.apply(MenuCommand::SettingsChanged(core));
        effects.save_settings = true;
        // The options file is read over the settings file at start: it must agree.
        self.save_options_file();
        self.run_effects(effects);
    }

    /// Load the campaign's first level for a new game.
    fn start_campaign(&mut self) {
        // T09-579: nothing of an earlier game.
        self.pending_carry = None;
        self.pending_team.clear();
        self.custom_run = false;
        let entries = self.levels.entries();
        let first = entries
            .iter()
            .find(|e| e.id.eq_ignore_ascii_case(FIRST_LEVEL))
            .or(entries.first());
        if let Some(id) = first.map(|e| e.id.clone()) {
            self.start_loading(&id);
            // A new game starts with its episode movie and the first level's intro.
            self.entry_movies = true;
        }
    }

    /// An input, and the sound it made if a menu took it.
    fn dispatch(&mut self, input: UiInput) {
        // T10-012b: while a pad types, its inputs are the on-screen keyboard's.
        if self.keyboard_nav(input) {
            return;
        }
        let before = self.menu_place();
        let on_button = matches!(
            (&before, input),
            (Some(Place::Menu(..)), UiInput::PointerReleased(p)) if self.menu.release_activates(p)
        );
        let asked = self.asks_yes_or_no();
        self.take_input(input);
        let swallows_back = self.swallows_back(before.as_ref(), asked);
        if self.menu_view.ready()
            && let Some(sound) = menu_view::click(
                before.as_ref(),
                self.menu_place().as_ref(),
                input,
                on_button,
                swallows_back,
            )
        {
            self.sound.menu_sound(sound);
        }
    }

    /// Whether a yes/no question is up.
    fn asks_yes_or_no(&self) -> bool {
        if let Some(profiles) = &self.profile_screen {
            profiles.view().question.is_some()
        } else if let Some(slots) = &self.slots {
            slots.asking()
        } else {
            matches!(self.state.scene, Scene::Menu) && self.menu.question_focus().is_some()
        }
    }

    /// Whether the Back just taken at `before` was swallowed: by the main menu, or by a yes/no popup that was
    /// `asked` before it and still is.
    fn swallows_back(&self, before: Option<&Place>, asked: bool) -> bool {
        let main_menu = matches!(before, Some(Place::Menu(ss2_ui::ScreenId::Title, _)))
            && self.coop_screen.is_none()
            && self.menu_place().as_ref() == before;
        main_menu || (asked && self.asks_yes_or_no())
    }

    fn take_input(&mut self, input: UiInput) {
        // A movie or a demo takes the screen: the menus behind it hear nothing.
        if self.movie.is_some() || self.demo.is_some() {
            return;
        }
        if let Some(wizard) = &mut self.wizard {
            wizard.handle(WizardInput::Ui(input));
            return;
        }
        if let Some(end) = &mut self.level_end {
            if end.screen.handle(input) {
                self.leave_statistics();
            }
            return;
        }
        if self.coop_screen.is_some() {
            self.coop_ui_input(input);
            return;
        }
        // T08-145: a finger has no Escape: the wait for the host has a Cancel button.
        if self.coop_wait
            && self.state.scene == Scene::Playing
            && let UiInput::PointerReleased(p) = input
            && crate::coop_app::cancel_rect().contains(p)
        {
            self.coop_leave = Some(LEFT_COOP.to_owned());
            return;
        }
        if self.profile_screen.is_some() {
            self.profiles_input(input);
            return;
        }
        if self.slots.is_some() {
            self.slots_input(input);
            return;
        }
        if self.setup.is_some() {
            self.setup_input(input);
            return;
        }
        let next_level_loads = self.loads_the_campaigns_next_level();
        match self.state.scene {
            Scene::Playing => match &mut self.phase {
                Some(Phase::Picking(picker)) => match picker.handle(input) {
                    // T10-164: the set-up screen comes before the game.
                    Some(PickerCommand::Start(id)) => self.open_setup(Some(id)),
                    Some(PickerCommand::Back) => {
                        self.leave_game();
                        self.state.scene = Scene::Menu;
                        self.menu.open_main();
                    }
                    None => {}
                },
                // The worker finishes on its own; its result is dropped.
                // T09-855: a joined player has no level list to go back to: it leaves the game.
                // T09-913: the campaign's next level is not given up for a list that has no way back to what the player carries.
                // T03-146: with a finger the Back swipe is not a decision to leave (a thumb that drifts in from the edge): it does
                // nothing here, the level is a few seconds from being read, and there is a way out when it asks for a tap. A
                // PC's Escape is. T10-212: nor does it drop any other level, or take a guest out of the co-op game.
                Some(Phase::Loading(_))
                    if input == UiInput::Nav(NavInput::Back) && self.touch_prefs.enabled => {}
                Some(Phase::Loading(_))
                    if input == UiInput::Nav(NavInput::Back) && next_level_loads =>
                {
                    self.back_to_the_main_menu(None);
                }
                Some(Phase::Loading(_)) if input == UiInput::Nav(NavInput::Back) => {
                    self.drop_pending_carry();
                    if self.coop.as_ref().is_some_and(|c| c.is_client()) {
                        self.coop_leave = Some(LEFT_COOP.to_owned());
                    } else {
                        self.phase = Some(Phase::Picking(self.new_picker()));
                    }
                }
                Some(Phase::Playing(_)) if input == UiInput::Nav(NavInput::Back) => self.pause(),
                _ => {}
            },
            Scene::Menu => {
                // The difficulty screen opens on the difficulty in force.
                self.menu.set_difficulty(&self.state.settings.difficulty);
                let commands = self.menu.handle(input);
                self.run_menu_commands(commands);
            }
        }
    }

    fn run_menu_commands(&mut self, commands: Vec<MenuCommand>) {
        for cmd in commands {
            let effects = self.state.apply(cmd.clone());
            match cmd {
                MenuCommand::StartGame => {
                    self.phase = Some(Phase::Picking(self.new_picker()));
                }
                MenuCommand::NewCampaign(difficulty) => self.new_campaign(difficulty),
                MenuCommand::Resume => {
                    if self.phase.is_none() {
                        self.phase = Some(Phase::Picking(self.new_picker()));
                    }
                    if self.is_playing() {
                        self.capture_cursor(true);
                    }
                }
                MenuCommand::QuitToMenu => {
                    // T08-073: a client that left goes back to the Join form (its last address is remembered).
                    let was_client = self.coop.as_ref().is_some_and(|c| c.is_client());
                    self.leave_game();
                    if was_client {
                        self.open_coop_menu();
                    }
                }
                MenuCommand::ContinueGame => self.continue_game(),
                MenuCommand::SaveGame => self.open_slots(SlotMode::Save),
                MenuCommand::LoadGame => self.open_slots(SlotMode::Load),
                MenuCommand::ChooseGameFolder => self.choose_game_folder(),
                MenuCommand::ContinuePlaying => self.continue_after_game_over(),
                MenuCommand::RestartLevel => self.restart_level(),
                MenuCommand::RestartChapter => {
                    self.restart_chapter();
                }
                MenuCommand::Cheat(button) => self.cheat_button(button),
                MenuCommand::OpenOptions => self.open_options(),
                MenuCommand::OpenProfiles => self.open_profiles(),
                MenuCommand::OpenProfileSettings => self.open_profile_settings(),
                MenuCommand::OpenCoop => self.open_coop_menu(),
                MenuCommand::OpenDemos => self.open_demos(),
                MenuCommand::OpenExtras => self.open_extras(),
                MenuCommand::OpenMods => self.open_mods(),
                MenuCommand::OpenGroup => self.open_group(),
                MenuCommand::OpenWebsite => self.open_website(),
                MenuCommand::UpdateGame => self.update_game(),
                MenuCommand::RestartProgram => self.restart_program(),
                MenuCommand::OpenPlayers => self.open_players(),
                MenuCommand::OpenLevelVote => self.open_level_vote(),
                MenuCommand::OpenSetup => self.open_setup(None),
                MenuCommand::OptionsApplied => {
                    self.options_applied();
                    continue;
                }
                MenuCommand::AutoDetectQuality => {
                    self.auto_detect_quality();
                    continue;
                }
                MenuCommand::ArrangeTouch => {
                    self.open_touch_editor();
                    continue;
                }
                // The built-in rows (no panel attached): T09-192's combo weapons row takes effect at once.
                MenuCommand::SettingsChanged(_) => self.settings_in_force(),
                _ => {}
            }
            self.run_effects(effects);
        }
    }

    /// The options screen was opened (T04-052): build it from what is in force now and give it to the menu.
    fn open_options(&mut self) {
        self.build_options(false);
    }

    /// The options screen built again where the player is on it (the language changed, so the captions are written anew): the same page, row and
    /// edits that wait for Apply (T10-193).
    fn open_options_in_place(&mut self) {
        self.build_options(true);
    }

    fn build_options(&mut self, in_place: bool) {
        // The window may have been resized by hand since: show its real size.
        if self.game.video.window_mode == WindowMode::Windowed
            && let Some(window) = &self.window
        {
            self.game.video.resolution = window.size();
        }
        let monitors = self
            .window
            .as_ref()
            .map(PlatformWindow::monitors)
            .unwrap_or_default();
        // The sizes offered are those of the monitor the window is on (T10-193).
        let here = self
            .window
            .as_ref()
            .and_then(PlatformWindow::current_monitor_index);
        // The anti-aliasing row lists the multisampling this device has (T04-029b).
        if let Some(r) = &self.renderer {
            let counts = r.msaa_counts();
            let unchosen = self
                .levels
                .vfs()
                .map_or(ss2_game::settings::DEFAULT_AA_LEVEL, |vfs| {
                    let tier = r.report().default_quality_tier();
                    crate::level_session::unchosen_anti_aliasing(tier, &counts, vfs)
                });
            ss2_game::settings::offer_anti_aliasing(&counts, unchosen);
        }
        // The crosshair rows show the profile's values until the player picks something.
        let shown = self.shown_settings();
        if let Some(mut panel) = options::panel(
            &shown,
            &options::resolutions(&monitors, here),
            self.controls.keys(),
            &self.key_defaults,
            self.touch_prefs
                .enabled
                .then_some(self.touch_prefs.settings),
            // The "Auto detect quality" button needs a renderer to test.
            self.renderer.is_some(),
            self.hud.strings(),
            &options::NetShown {
                languages: &crate::strings::folders(self.levels.vfs()),
                prefs: &self.coop_ux.prefs,
                net_graph: self.dev.net_graph_on(),
                hosting: self.hosting_coop(),
            },
        ) {
            // Listed when the screen is built: a device plugged in later is there the next time.
            panel.set_choices(
                ss2_game::settings::OUTPUT_DEVICE_ROW,
                ss2_game::settings::output_device_words(
                    &self.sound.output_devices(),
                    shown.output_device.as_deref(),
                ),
            );
            // "Default settings" is what this machine started with, not the best preset (T10-205).
            if let Some(renderer) = &self.renderer {
                panel.default_to_preset(
                    ss2_game::settings::QUALITY_PRESET_ROW,
                    renderer.report().default_quality_tier().name(),
                );
            }
            self.profile_trip.open_page(&mut panel);
            if self.touch_prefs.enabled && !self.pad_in_use {
                panel.set_hint("sprint", files_flow::TOUCH_SPRINT_HINT);
            }
            // A guest's own difficulty is for his next game (T09-237): the row says so.
            if self
                .coop
                .as_ref()
                .is_some_and(crate::coop_app::CoopApp::is_client)
            {
                panel.set_hint("difficulty", files_flow::GUEST_DIFFICULTY_HINT);
                for rule in files_flow::GUEST_RULES {
                    panel.set_hint(rule, files_flow::GUEST_RULE_HINT);
                }
            }
            if in_place {
                self.menu.replace_options_panel(panel);
            } else {
                self.menu.set_options_panel(panel);
            }
        }
    }

    /// The settings in force with the crosshair rows filled in from the profile where the player has chosen nothing (what the screen shows).
    fn shown_settings(&self) -> GameSettings {
        let profile = self.profile_crosshair.shown();
        let mine = self.game.crosshair;
        let mut shown = self.game.clone();
        shown.crosshair = ss2_game::settings::CrosshairSettings {
            picture: mine.picture.or(profile.picture),
            color: mine.color.or(profile.color),
            size: mine.size.or(profile.size),
        };
        shown
    }

    /// "Auto detect quality" (T10-143): test how fast the adapter fills the screen and choose the preset for that; a software adapter, or a test that
    /// fails, takes the preset the adapter's report suggests.
    fn auto_detect_quality(&mut self) {
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        let suggested = renderer.report().default_quality_tier();
        let tier = if renderer.report().is_software() {
            suggested
        } else {
            match renderer.measure_fill_rate() {
                Ok(rate) => {
                    tracing::info!(gigapixels_per_second = rate, "performance test");
                    ss2_render::tier_for_fill_rate(rate)
                }
                Err(e) => {
                    tracing::warn!("the performance test failed: {e}");
                    suggested
                }
            }
        };
        for command in self.menu.options_auto_detect(tier.name()) {
            if command == MenuCommand::OptionsApplied {
                self.options_applied();
            }
        }
    }

    /// The applied values of the options screen changed (an edit, Apply, Defaults, a countdown kept or put back): put every difference to work and save.
    fn options_applied(&mut self) {
        self.read_options();
        self.settle_options();
    }

    /// The part of [`App::options_applied`] that reads the screen.
    fn read_options(&mut self) {
        let Some(screen) = self.menu.options_screen() else {
            return;
        };
        let keys = self
            .controls
            .keys()
            .clone()
            .with_rows(|id| screen.applied(id).map(str::to_owned));
        // T03-052: the touch controls' rows (there only while the controls are on).
        let touch = crate::touch_options::settings_over(screen, self.touch_prefs.settings);
        let shown = self.shown_settings();
        let new = match applied_settings_over(screen, &shown) {
            Ok(mut new) => {
                new.crosshair = keep_unchosen(
                    &self.game.crosshair,
                    &new.crosshair,
                    &self.profile_crosshair,
                );
                new
            }
            Err(e) => {
                tracing::warn!("cannot read the options screen: {e}");
                return;
            }
        };
        if touch != self.touch_prefs.settings {
            self.set_touch_settings(touch);
        }
        self.net_options_applied();
        if keys != *self.controls.keys() {
            if let Some(path) = &self.bindings_path {
                crate::write_trouble::report(
                    crate::write_trouble::Kind::Settings,
                    path,
                    keys.save(path),
                );
            }
            self.controls.set_keys(keys);
        }
        self.apply_game_settings(new);
    }

    /// Put every difference between `new` and the settings in force to work and save: what the options screen and the
    /// console's sound variables (T06-025) both end in.
    fn apply_game_settings(&mut self, new: GameSettings) {
        if new == self.game {
            return;
        }
        let old = std::mem::replace(&mut self.game, new);
        self.crosshair = self.profile_crosshair.chosen(&self.game.crosshair);
        // The settings file's share goes through the same state change the built-in rows use.
        let mut core = self.state.settings.clone();
        self.game.write_core(&mut core);
        let mut effects = self.state.apply(MenuCommand::SettingsChanged(core));
        let display_changed = (old.video.window_mode, old.video.resolution)
            != (self.game.video.window_mode, self.game.video.resolution);
        if display_changed {
            // T10-193: until the player keeps it the files have the old one, so that a picture they cannot use and a killed game start again as before.
            let asking = self
                .menu
                .options_screen()
                .is_some_and(ss2_ui::settings_model::SettingsScreen::is_confirming);
            if asking {
                self.on_disk.hold_display(crate::on_disk::Display::of(&old));
            }
        }
        if display_changed && let Some(window) = &self.window {
            // The window layer takes the mode and the size together, on the monitor the window is on.
            let plan = window.set_display(&self.game.video.display_request_here());
            tracing::info!(mode = ?plan.mode, "display changed");
            // The next start opens a fullscreen window on the monitor it is on now.
            if plan.mode != ResolvedMode::Windowed
                && let Some(monitor) = plan
                    .monitor
                    .and_then(|i| window.monitors().into_iter().nth(i))
            {
                self.game.video.monitor = monitor.name;
            }
        }
        effects.set_fullscreen = None;
        if old.quality != self.game.quality {
            self.quality = self.game.quality.clone();
            self.rebuild_dynamic_resolution();
            if let Some(r) = self.renderer.as_mut() {
                r.set_world_sampling(WorldSampling::from_quality(&self.quality, 16));
                r.set_view_distance(self.quality.view_distance);
                r.set_lod_bias(model_lod_bias(&self.quality, self.levels.vfs()));
            }
        }
        if (old.audio.voice, old.audio.ui) != (self.game.audio.voice, self.game.audio.ui) {
            self.sound
                .set_extra_volumes(self.game.audio.voice, self.game.audio.ui);
        }
        self.sound.set_max_sounds(self.game.audio.max_sounds);
        self.sound
            .set_output_device(self.game.output_device.clone());
        if old.audio.voice_high != self.game.audio.voice_high {
            self.sound
                .set_voice_attenuation(self.game.audio.voice_attenuation());
        }
        // T09-237: the difficulty of a co-op game is the host's; a client's own setting waits
        // for its next game of its own.
        let may_change_difficulty = ss2_game::coop_rules::may_change_difficulty(
            self.coop
                .as_ref()
                .is_some_and(crate::coop_app::CoopApp::is_client),
        );
        if may_change_difficulty
            && old.gameplay.difficulty != self.game.gameplay.difficulty
            && let Some(Phase::Playing(playing)) = &mut self.phase
        {
            playing
                .session
                .set_difficulty(self.game.gameplay.difficulty);
        }
        if old.rules != self.game.rules
            && let Some(Phase::Playing(mut playing)) = self.phase.take()
        {
            self.set_session_rules(&mut playing.session);
            self.phase = Some(Phase::Playing(playing));
        }
        if old.language != self.game.language {
            self.load_language();
            // The open screen's captions are in the old language still.
            self.relabel_options = true;
        }
        if old.gameplay.sprinting != self.game.gameplay.sprinting
            && let Some(Phase::Playing(playing)) = &mut self.phase
        {
            playing
                .session
                .game_mode_mut()
                .rules_mut()
                .set_sprint_enabled(self.game.gameplay.sprinting);
        }
        self.settings_in_force();
        effects.save_settings = true;
        self.save_options_file();
        self.run_effects(effects);
    }

    /// The touch controls' size, opacity, hand or look speed changed on the options screen: put it to work and keep it in `touch.toml`.
    fn set_touch_settings(&mut self, settings: ss2_platform::touch_controls::TouchSettings) {
        // T03-153: a ready-made layout is made anew for the new size or hand.
        if let Some((size, insets)) = self.window.as_ref().map(|w| (w.size(), w.safe_insets())) {
            self.touch_prefs.layout = self.touch_arranged.follow(
                self.touch_prefs.settings,
                settings,
                &self.touch_prefs.layout,
                size,
                (insets.left, insets.top, insets.right, insets.bottom),
            );
        }
        self.touch_prefs.settings = settings;
        if let Some(controls) = &mut self.touch_controls {
            controls.set_settings(settings);
        }
        self.save_touch_file();
    }

    /// Write what the player chose of the touch controls to `touch.toml`.
    fn save_touch_prefs(&self) {
        let Some(path) = &self.touch_path else { return };
        let existing = std::fs::read_to_string(path).ok();
        let text = crate::touch_options::file_text(
            existing.as_deref(),
            self.touch_prefs.settings,
            &self.touch_prefs.layout,
        );
        crate::write_trouble::report(
            crate::write_trouble::Kind::Settings,
            path,
            crate::write_trouble::write_replacing(path, text.as_bytes()),
        );
    }

    /// Whatever the running level takes from the settings file's values: today the combo weapons option (T09-192).
    fn settings_in_force(&mut self) {
        let combo = combo_option(self.combo_weapons, &self.state.settings);
        if let Some(Phase::Playing(playing)) = &mut self.phase
            && let Some(weapons) = playing.weapons.as_mut()
        {
            weapons.set_combo_weapons(combo);
        }
    }

    /// "Choose Game Folder...": show the wizard over the menu.
    fn choose_game_folder(&mut self) {
        let Some(make) = &self.choose_folder else {
            tracing::warn!(
                "cannot choose another game folder: there is no configuration folder to remember it in"
            );
            return;
        };
        let mut wizard = make();
        wizard.set_strings(self.hud.strings().clone());
        self.leave_game();
        self.wizard = Some(wizard);
        self.wizard_from_menu = true;
    }

    /// "Continue Playing" from the game-over screen (T09-054, boot type 4,
    /// `docs/re/chapter-restore-players.md` section 5a): respawn with the statistics frozen
    /// (`PlaySession::continue_after_game_over`), then recapture the mouse — the scene is
    /// already back to `Playing` by the time this runs (`AppState::apply`).
    fn continue_after_game_over(&mut self) {
        let Some(Phase::Playing(playing)) = &mut self.phase else {
            return;
        };
        playing.session.continue_after_game_over();
        if drop_what_was_restored(playing, &mut self.hud, &mut self.sound) {
            self.hud.restart_fade();
        }
        let combo = combo_option(self.combo_weapons, &self.state.settings);
        reboot_player(
            playing,
            self.levels.vfs(),
            combo,
            self.game.gameplay.prefers_third_person,
            &mut self.sound,
        );
        if self.is_playing() {
            self.capture_cursor(true);
        }
    }

    /// "Restart Chapter" of the in-game menu (T09-241, boot type 3): the session puts the world back to the current
    /// chapter and rebuilds the players from the chapter's saved player (a co-op host tells the clients by
    /// `ChapterRestored`), then what is held (weapons) is built again as after a death. Whether there was one to restart.
    fn restart_chapter(&mut self) -> bool {
        // T09-913: the chapter is the host's to start again (a replica restarts nothing), and the player is told.
        let client = self.is_coop_client();
        let Some(Phase::Playing(playing)) = &mut self.phase else {
            return false;
        };
        // T08-162: nobody sits at a server, so there it is a vote, and the server says what came of it.
        let voted = nobody_hosts(&playing.session)
            && (self.coop.as_mut())
                .is_some_and(|c| c.say(&mut playing.session, dedicated::RESTART_WORD));
        let restarted = !client && playing.session.restart_chapter();
        if restarted {
            if drop_what_was_restored(playing, &mut self.hud, &mut self.sound) {
                self.hud.restart_fade();
            }
            let combo = combo_option(self.combo_weapons, &self.state.settings);
            reboot_player(
                playing,
                self.levels.vfs(),
                combo,
                self.game.gameplay.prefers_third_person,
                &mut self.sound,
            );
        } else if client {
            if !voted {
                self.note("Only the host can restart the chapter");
            }
        } else {
            self.note("This level has no chapter to restart");
        }
        // T08-083: the menu is gone either way (a level without a chapter chain restarts nothing).
        if self.is_playing() {
            self.capture_cursor(true);
        }
        restarted
    }

    /// "Restart Level" from the game-over screen (T09-054, boot type 5,
    /// `docs/re/chapter-restore-players.md` §2.2): the level is loaded again, behind the loading screen, as a fresh
    /// pick of it is, and so goes through [`App::enter_play`] exactly as a fresh pick would: every reset (health,
    /// armour, ammunition, weapons, lives, kills) is the same one a new session already gets. What play does not change
    /// of the level is not read and uploaded again (T02-049, [`again`]).
    fn restart_level(&mut self) {
        // T08-022c: the level is the host's to start again.
        if self.is_coop_client() {
            self.note("Only the host can restart the level");
            return;
        }
        let Some(Phase::Playing(playing)) = &self.phase else {
            return;
        };
        let id = playing.level_id.clone();
        self.start_loading(&id);
    }

    fn run_effects(&mut self, fx: Effects) {
        if fx.exit {
            self.exit = true;
        }
        if let (Some(vsync), Some(r)) = (fx.set_vsync, self.renderer.as_mut()) {
            r.set_vsync(vsync);
        }
        if let (Some(full), Some(w)) = (fx.set_fullscreen, self.window.as_ref()) {
            w.set_fullscreen(full);
        }
        if fx.save_settings {
            self.save_settings_file();
        }
    }

    /// A key or mouse button while the Controls tab waits for one to bind: it goes to the row, not to the menu. `true` when the event was used.
    fn menu_capture(&mut self, event: &PlatformEvent) -> bool {
        if !self.menu.options_capturing() {
            return false;
        }
        let PlatformEvent::Input(input) = event else {
            return false;
        };
        // T10-012b: a text row (the player's name) takes typed text, Backspace, Enter and Esc.
        if self.menu.options_typing() {
            use ss2_ui::TextEdit;
            let edit = match input {
                InputEvent::Text(text) => TextEdit::Text(text),
                InputEvent::Key {
                    key: KeyCode::Backspace,
                    pressed: true,
                    ..
                } => TextEdit::Backspace,
                InputEvent::Key {
                    key: KeyCode::Enter | KeyCode::NumpadEnter,
                    pressed: true,
                    repeat: false,
                } => TextEdit::Finish(true),
                InputEvent::Key {
                    key: KeyCode::Escape,
                    pressed: true,
                    ..
                } => TextEdit::Finish(false),
                _ => return false,
            };
            let commands = self.menu.options_edit(edit);
            self.run_menu_commands(commands);
            return true;
        }
        // T03-112: a finger is not the left mouse button here. Bound to one, a button on the screen would fire as well, for it
        // sends the first binding of its action. The tap goes to the menu, which stops waiting and leaves the old binding.
        if self.finger_click {
            return false;
        }
        let pad = self
            .menu
            .options_capturing_row()
            .is_some_and(|row| row.starts_with(ss2_ui::options_panel::PAD_ROW_PREFIX));
        let (name, clear) = match controls::capture_of(input, pad) {
            controls::Capture::Pass => return false,
            controls::Capture::Wait => return true,
            controls::Capture::Take(name) => (name, false),
            controls::Capture::Clear => (None, true),
        };
        // A direction of the D-pad that was bound must not then move the focus while it is held.
        self.dpad_xy = (0.0, 0.0);
        let commands = self.menu.options_capture(name.as_deref(), clear);
        self.run_menu_commands(commands);
        true
    }

    fn key_pressed(&mut self, key: KeyCode, repeat: bool) {
        if key == KeyCode::F12 {
            if !repeat {
                self.capture_pending = self.screenshot_dir.is_some();
                if !self.capture_pending && self.frames_left.is_none() {
                    tracing::warn!("no screenshot folder is available");
                }
            }
        } else if self
            .controls
            .is_bound(controls::QUICK_LOAD, Binding::Key(key))
            // T10-166: a key the menus go by stays theirs, or the menu over a game could not be walked through.
            && nav_for_key(key).is_none()
            && matches!(self.phase, Some(Phase::Playing(_)))
        {
            // T10-045: the quick load also works from the pause and game-over screens.
            if !repeat {
                self.close_slots();
                self.state.scene = Scene::Playing;
                self.quick_load();
            }
        } else if key == KeyCode::F1
            && self.state.scene == Scene::Menu
            && self.slots.is_none()
            && self.open_cheats_page()
        {
        } else if key == KeyCode::F1
            && self.state.scene == Scene::Menu
            && self.slots.is_none()
            && self.setup.is_none()
            && self.menu.screen() == ss2_ui::ScreenId::Difficulty
        {
            // T10-164: the original's way from the difficulty screen to the set-up.
            self.open_setup(None);
        } else if self.profile_key(key) {
            // The list's own keys (new, change name, delete) were taken.
        } else if let Some(nav) = nav_for_key(key)
            // Backspace is Back too: its repeats are for text fields.
            && !(repeat && nav == NavInput::Back)
        {
            let naming =
                self.slots.as_ref().is_some_and(SlotScreen::naming) || self.profile_naming();
            self.dispatch(UiInput::Nav(nav));
            // Space opened the "Enter name" popup: its text must not be typed into it.
            let named =
                self.slots.as_ref().is_some_and(SlotScreen::naming) || self.profile_naming();
            if !naming && named {
                self.wizard_keys.swallow_text_of(key);
            }
        }
    }

    /// Input while a level is being played: Esc and Start pause, a click takes the mouse back (after focus was
    /// lost), F12 still takes a screenshot, everything else goes to the controls.
    fn play_input(&mut self, input: InputEvent) {
        if matches!(
            input,
            InputEvent::MouseButton {
                button: MouseButton::Left,
                ..
            }
        ) {
            self.menu_press = None;
        }
        // T09-580, T09-581: while a cutscene camera is the view a fire press skips it, and no press
        // does what it does in play.
        let cutscene = self.cutscene_is_view();
        if cutscene && crate::cutscene_view::is_skip_input(&input, self.controls.keys()) {
            self.skip_cutscene();
        }
        // T10-008: while Netricsa's page is open the keys are its own.
        if self.netricsa_open() {
            self.netricsa_input(&input);
            return;
        }
        match input {
            InputEvent::Key {
                key: KeyCode::Escape,
                pressed: true,
                ..
            }
            | InputEvent::GamepadButton {
                button: GamepadButton::Start,
                pressed: true,
                ..
            } => self.pause(),
            // T10-166: the mouse alone has to get out of a level too: its Back button, where the player did not bind it.
            InputEvent::MouseButton {
                button: MouseButton::Back,
                pressed: true,
            } if !self
                .controls
                .keys()
                .in_use(Binding::Mouse(MouseButton::Back)) =>
            {
                self.pause()
            }
            InputEvent::Key {
                key: KeyCode::F12,
                pressed: true,
                repeat,
            } => self.key_pressed(KeyCode::F12, repeat),
            other => {
                if let Some((binding, pressed, repeat)) = crate::play_input::binding_of(&other) {
                    self.bound_input(binding, pressed, repeat, cutscene);
                }
                if let InputEvent::Scroll { dy, .. } = other
                    && !cutscene
                {
                    // T09-036: the wheel already scrolls the level picker (`AppHandler::event`); here,
                    // `play_input` only runs while actually playing, so this is the one place it
                    // cycles weapons instead.
                    if let Some(req) = scroll_switch_request(self.weapon_wheel.turn(dy)) {
                        self.request_weapon_switch(req);
                    }
                }
                let triggers = [GamepadAxis::LeftTrigger, GamepadAxis::RightTrigger]
                    .map(|axis| (axis, self.controls.trigger_down(axis)));
                self.controls.on_event(&other);
                // T10-115: a trigger pulled or let go is a button press for what a button does beyond holding
                // (the sniper zoom of the alternative fire).
                for (axis, was) in triggers {
                    let now = self.controls.trigger_down(axis);
                    if now != was {
                        let binding = Binding::GamepadAxis {
                            axis,
                            positive: true,
                        };
                        // A trigger pulled during a cutscene is a fire press: it skips.
                        if now
                            && cutscene
                            && crate::cutscene_view::is_skip_binding(binding, self.controls.keys())
                        {
                            self.skip_cutscene();
                        }
                        self.bound_input(binding, now, false, cutscene);
                    }
                }
            }
        }
    }

    /// A key or button of the controls went down or up while playing: what the actions of its bindings do beyond what the controls hold
    /// ([`crate::controls`]).
    fn bound_input(&mut self, binding: Binding, pressed: bool, repeat: bool, cutscene: bool) {
        use controls::{ALT_FIRE, CHOOSE_LEFT, QUICK_LOAD, QUICK_SAVE, TOGGLE_DUAL};
        if pressed && !repeat {
            if cutscene
                && !crate::cutscene_view::is_skip_binding(binding, self.controls.keys())
                && let Some(Phase::Playing(playing)) = &mut self.phase
            {
                playing.skip_hint.ask(binding);
            }
            // A click also takes the mouse back after a lost focus, whatever the button does.
            if binding == Binding::Mouse(MouseButton::Left) {
                self.capture_cursor(true);
            }
            if self.controls.is_bound(QUICK_SAVE, binding) {
                // T10-045: the original's quick save and quick load keys.
                self.quick_save();
            }
            if self.controls.is_bound(QUICK_LOAD, binding) {
                self.quick_load();
            }
            if !cutscene {
                if self.controls.is_bound(controls::DISPLAY_NETRICSA, binding) {
                    self.toggle_netricsa();
                }
                if self.controls.is_bound(ALT_FIRE, binding) {
                    self.toggle_sniper_zoom();
                }
                // T09-037: the combo weapons keys (nothing without the option).
                if self.controls.is_bound(TOGGLE_DUAL, binding)
                    && (!controls::is_pad(binding)
                        || self.pad_combo.press(self.clock, self.both_hands_armed()))
                {
                    self.toggle_dual_wielding();
                }
            }
        }
        if !pressed
            && controls::is_pad(binding)
            && self.controls.is_bound(TOGGLE_DUAL, binding)
            && self.pad_combo.release(self.clock)
            && !cutscene
        {
            self.toggle_dual_wielding();
        }
        // T10-010b: the scope of a player who holds it goes with the button.
        if !pressed
            && self.controls.is_bound(ALT_FIRE, binding)
            && self.game.accessibility.scope == ss2_ui::accessibility::HoldMode::Hold
            && let Some(Phase::Playing(playing)) = &mut self.phase
            && let Some(zoom) = playing.sniper_zoom.as_mut()
        {
            zoom.deactivate();
        }
        if self.controls.is_bound(CHOOSE_LEFT, binding)
            && let Some(Phase::Playing(playing)) = &mut self.phase
            && let Some(weapons) = playing.weapons.as_mut()
        {
            weapons.bar_dual_wielding(dual_barred(&playing.session, playing.sniper_zoom.as_ref()));
            weapons.hold_choose_left(pressed && !cutscene);
        }
        // T09-185, T09-186: the weapon keys (`crate::weapon_keys`): a slot or the last weapon on the press,
        // next and previous on the release; a held key asks once.
        // T09-855: and none while the level is still being entered: it would act at its start.
        if !cutscene
            && !self.entering()
            && self.controls.is_weapon_key(binding)
            && let Some(req) = self.controls.weapon_event(binding, pressed, repeat)
        {
            self.request_weapon_switch(req);
        }
    }

    /// The places the team marked and the other players' names (T08-044), over the picture that fills `area`. They
    /// are where the player's own view has them, so a scene, which is seen from elsewhere, has none (T09-869).
    /// Whether the co-op overlays (the deaths, name tags, pings, chat, "Watching", score table) are drawn: over the level, not over
    /// the statistics screen that ends it (T10-196; with the menu's skin they were not drawn there, without it they were).
    fn shows_co_op_overlays(&self) -> bool {
        self.state.scene == Scene::Playing && self.level_end.is_none()
    }

    fn draw_team_marks(&mut self, area: ss2_ui::Rect) {
        if self.cutscene_is_view() {
            return;
        }
        if let Some(Phase::Playing(playing)) = &self.phase {
            playing.ping_marks.draw(&mut self.draw_list, area);
        }
        crate::name_tags::draw(&self.name_tags, &mut self.draw_list, area);
    }

    /// Whether a cutscene camera is the view of the level being played.
    fn cutscene_is_view(&self) -> bool {
        matches!(&self.phase, Some(Phase::Playing(playing))
            if playing.session.gameplay().current_camera().is_some())
    }

    /// `UserBreak` of the camera that plays (T09-107): the world stops it when user break is enabled
    /// (`EnableUserBreak`, on by default) and returns the player's view.
    fn skip_cutscene(&mut self) {
        // T08-075: a client's camera is the host's; the press goes to the host, which breaks the camera and tells the
        // end (the original sends `UserBreak` to the host).
        if let Some(coop) = self.coop.as_mut()
            && coop.is_client()
        {
            coop.note_skip();
            return;
        }
        let Some(Phase::Playing(playing)) = &mut self.phase else {
            return;
        };
        if playing.session.gameplay().current_camera().is_some() {
            // T08-171: with guests it is a vote; alone he has the majority.
            playing
                .session
                .vote_to_skip(ss2_game::coop::PlayerSlot::HOST);
            if playing.session.gameplay().current_camera().is_none() {
                playing.cutscene_lock.skipped();
            }
        }
    }

    /// The alternative-fire button (T09-015): while the sniper rifle is held it toggles the zoom
    /// ([`SniperZoom`]); with any other weapon it does nothing (none of the others has an
    /// alternative fire).
    fn toggle_sniper_zoom(&mut self) {
        let Some(Phase::Playing(playing)) = &mut self.phase else {
            return;
        };
        if playing.session.weapons_put_down()
            || !playing
                .weapons
                .as_ref()
                .is_some_and(PlayerWeapons::may_zoom)
        {
            return;
        }
        // With combo weapons the button fires the left hand.
        if playing
            .weapons
            .as_ref()
            .is_some_and(PlayerWeapons::fires_separately)
        {
            return;
        }
        if playing.sniper_zoom.is_none() {
            playing.sniper_zoom = playing.first_use.zoom();
        }
        if let Some(zoom) = playing.sniper_zoom.as_mut() {
            let zoomed = zoom.toggle();
            tracing::info!(zoomed, "sniper zoom");
        }
    }

    /// Whether the combo weapons are switched on in the level being played.
    fn both_hands_armed(&self) -> bool {
        matches!(&self.phase, Some(Phase::Playing(playing))
            if playing.weapons.as_ref().is_some_and(|w| w.fires_separately()))
    }

    /// The combo weapons key (T09-037); ignored while riding, carrying or zoomed.
    fn toggle_dual_wielding(&mut self) {
        let Some(Phase::Playing(playing)) = &mut self.phase else {
            return;
        };
        let barred = dual_barred(&playing.session, playing.sniper_zoom.as_ref());
        if let Some(weapons) = playing.weapons.as_mut() {
            weapons.bar_dual_wielding(barred);
            weapons.toggle_dual_wielding();
        }
    }

    /// Ask the playing session's own [`PlayerWeapons`] to switch, logging why not when it is
    /// denied (`SwitchDenied::NotOwned`/`Empty`) — a no-op outside [`Phase::Playing`] or without
    /// a weapon inventory at all (no game data, module docs).
    fn request_weapon_switch(&mut self, req: SwitchRequest) {
        let Some(Phase::Playing(playing)) = &mut self.phase else {
            return;
        };
        let Some(weapons) = playing.weapons.as_mut() else {
            return;
        };
        let Some(vfs) = self.levels.vfs() else {
            return;
        };
        if let Err(e) = weapons.request_switch(req, &mut playing.weapon_cache, vfs) {
            tracing::debug!(request = ?req, reason = ?e, "weapon switch denied");
        }
    }

    /// Keyboard input while the wizard shows: F12 still takes a screenshot, keys and text go to the wizard.
    fn wizard_input(&mut self, input: &InputEvent) {
        if let InputEvent::Key {
            key: KeyCode::F12,
            pressed: true,
            repeat,
        } = input
        {
            self.key_pressed(KeyCode::F12, *repeat);
            return;
        }
        if let Some(wizard) = &mut self.wizard {
            let typing = wizard.typing();
            if let Some(input) = self.wizard_keys.map(input, typing) {
                wizard.handle(input);
            }
        }
    }

    /// Collect the wizard's finished work: when a folder is ready its levels replace the ones offered so far.
    fn poll_wizard(&mut self) {
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        match wizard.poll() {
            Outcome::Continue => {}
            Outcome::Ready(levels) => {
                self.use_levels(*levels);
                self.close_wizard();
                self.mods_of_new_folder();
            }
            // Opened from the menu, quitting goes back to it with the levels of before.
            Outcome::Quit if self.wizard_from_menu => self.close_wizard(),
            Outcome::Quit => self.exit = true,
        }
    }

    /// Play with `levels` from now on: another install (the wizard) or other mods (the mod page). Only from a menu with no
    /// level behind it: everything read from the old files is dropped, to be read again from the new ones.
    fn use_levels(&mut self, levels: Levels) {
        if let Some(vfs) = levels.shared_vfs() {
            self.sound.set_vfs(vfs);
        }
        // Not in unit tests: the hash is the process's own, and the co-op tests run beside this.
        #[cfg(not(test))]
        crate::coop_net::set_mods(levels.mods().map_or(&[], |m| m.active.as_slice()));
        self.levels = Arc::new(levels);
        if let Some(r) = self.renderer.as_mut() {
            r.set_lod_bias(model_lod_bias(&self.quality, self.levels.vfs()));
        }
        // The profile of the newly chosen install may have other keys.
        let imported = self
            .levels
            .vfs()
            .map(controls::import_profile)
            .unwrap_or_default();
        self.profile_crosshair = CrosshairChoice::from_imported(&imported);
        self.hud.drop_assets(self.renderer.as_mut());
        self.load_language();
        self.crosshair = self.profile_crosshair.chosen(&self.game.crosshair);
        self.key_defaults = KeyMap::standard().with_profile(&imported.keys);
        let keys = self
            .key_defaults
            .clone()
            .load_over(self.bindings_path.as_deref());
        self.controls.set_keys(keys);
        self.install_ramp = self
            .levels
            .vfs()
            .map(crate::display_ramp::from_install)
            .unwrap_or_default();
        self.loading_screen.forget(self.renderer.as_mut());
        self.hot_reload = Default::default();
        self.slots_picture = None;
        self.menu_view.reset(self.renderer.as_mut());
        self.menu.set_original(false);
    }

    fn close_wizard(&mut self) {
        self.wizard = None;
        self.wizard_from_menu = false;
        self.state.scene = Scene::Menu;
        self.menu.open_main();
    }

    /// Whether something runs that is watched with the hands off everything: a film, a demo, a scene of a level, the wait
    /// for the others.
    fn is_watched(&self) -> bool {
        self.window_focused
            && !self.minimised
            && (self.movie.is_some()
                || self.demo.is_some()
                || self.coop_wait
                || self.is_playing() && self.cutscene_is_view())
    }

    /// [`Self::advance`], and again as often as a recording that is watched faster asks for (T08-025e).
    fn advance_as_watched(&mut self, dt: f32) {
        let began = Instant::now();
        let mut steps = 0_u8;
        loop {
            self.advance(dt);
            steps += 1;
            let plays = self.state.scene == Scene::Playing
                && self.coop_leave.is_none()
                && self.movie.is_none()
                && self.level_end.is_none()
                && matches!(&self.phase, Some(Phase::Playing(p)) if p.entry.is_none());
            let watch = self.coop.as_mut().and_then(crate::coop_app::CoopApp::watch);
            if !plays || !watch.is_some_and(|w| w.goes_on(steps, began)) {
                break;
            }
        }
    }

    /// Advance the game scene by `dt` seconds.
    fn advance(&mut self, dt: f32) {
        if self.is_watched() {
            ss2_platform::awake::somebody_is_here();
        }
        // T08-043: a co-op client whose host is gone (or changed level) goes back to the menu, with the reason in the title.
        if let Some(reason) = self.coop_leave.take() {
            // T09-269: the host left after the campaign's end: this screen plays its own end sequence to the menu.
            if self.campaign_ending {
                tracing::info!("co-op: the host is gone; the end sequence goes on alone: {reason}");
                self.coop = None;
                self.coop_done = true;
                return;
            }
            tracing::warn!("co-op: leaving the game: {reason}");
            let watched = self.coop.as_ref().is_some_and(|c| c.is_recording());
            self.coop_wait = false;
            self.coop_lookup = None;
            self.coop = None;
            self.coop_done = true;
            self.leave_game();
            self.state.scene = Scene::Menu;
            self.menu.open_main();
            if watched {
                self.recording_ended(&reason);
                return;
            }
            self.join_ended(&reason); // T08-062: back to the Join form with the reason
            if let Some(window) = &self.window {
                window.set_title(&format!("SS2RS - {reason}"));
            }
            return;
        }
        if self.coop_wait && self.coop_leave.is_none() {
            self.coop_wait_step();
            return;
        }
        let time_factor = self.time_factor();
        self.tell_part();
        // T10-165: a demo has the screen.
        if self.demo.is_some() {
            self.advance_demo(dt);
            return;
        }
        // A story movie stands over everything, the world included.
        if self.movie.is_some() {
            if let Some(coop) = &mut self.coop {
                coop.idle();
            }
            self.advance_movie(dt);
            return;
        }
        // T08-171: a host with no movie on its screen (a server has none): the world stands while the team watches.
        if self.level_end.is_none()
            && matches!(self.phase, Some(Phase::Playing(_)))
            && let Some(coop) = self.coop.as_mut().filter(|c| c.is_showing())
        {
            coop.idle();
            return;
        }
        // T10-020b: the world stands while its statistics are read.
        if let Some(end) = &mut self.level_end {
            if let Some(coop) = &mut self.coop {
                coop.idle();
                // T10-077: the host may leave, or be done reading first, whether this player is or not.
                self.coop_leave = coop.ended();
                if !self.campaign_ending
                    && let Some(level) = coop.level_to_follow()
                {
                    tracing::info!(%level, "co-op: the host goes on to the next level");
                    self.start_loading(&level);
                    self.entry_movies = true;
                    return;
                }
            }
            end.screen.update(dt);
            // T10-044: the counting loop plays while a counter rises; the one-shots as they come.
            match (end.screen.counting() && self.window_focused, end.loop_voice) {
                (true, None) => {
                    end.loop_voice = self.sound.statistics_sound(StatisticsSound::Count, true);
                }
                (false, Some(voice)) => {
                    self.sound.stop_statistics_sound(voice);
                    end.loop_voice = None;
                }
                _ => {}
            }
            for sound in end.screen.take_sounds() {
                self.sound.statistics_sound(sound, false);
            }
            return;
        }
        // T03-101: a level is played at steps of at most a tenth of a second, as the original's world is and as the player's
        // own walking already was (`ss2_physics::controller::MAX_FRAME`). A frame that took longer (the machine slept, a
        // debugger stopped it, a disk spun up, the window was dragged) is not played to its end: the whole stall went into
        // the level's time (the statistics and the par time), every enemy's and door's clock, and every shot's flight.
        let dt = if matches!(self.phase, Some(Phase::Playing(_))) {
            dt.min(MAX_WORLD_STEP)
        } else {
            dt
        };
        // T09-577: at the next frame, when the chapter's first one is whole.
        if self.state.scene == Scene::Playing && std::mem::take(&mut self.autosave_due) {
            let mut since = Instant::now();
            self.autosave();
            frame_stats::step(&mut self.stats, "the save", &mut since);
        }
        self.tell_save_problems();
        self.tell_memory_notes();
        // T08-114: somebody with lives joined a host whose team had run out of them: the game goes on, and what the
        // game-over screen offers would throw it back to its chapter.
        if self.coop.is_some()
            && self.state.scene == Scene::Menu
            && self.menu.screen() == ss2_ui::ScreenId::GameOver
            && matches!(&self.phase, Some(Phase::Playing(p)) if !p.session.game_over())
        {
            self.menu.open_pause();
        }
        // T10-158: a single-player game also stands behind the console, as in the original.
        let console = self.console_holds_the_world();
        let standing = self.state.scene == Scene::Playing && (self.netricsa_open() || console);
        // T10-196: while the sound waits (the window lost its focus) the conversation's lines wait with their voices.
        self.hud
            .hold_lines(self.coop.is_some() && !self.window_focused);
        let mut follow_level: Option<String> = None;
        let mut client_end: Option<String> = None; // T09-269
        let mut level_over: Option<LevelOver> = None; // T09-913
        match &mut self.phase {
            Some(Phase::Loading(loading)) => {
                if let Some(coop) = &mut self.coop {
                    coop.idle();
                }
                if let Some(result) = loading.poll(dt) {
                    let name = loading.name.clone();
                    let id = loading.id.clone();
                    let kept = loading.kept.take();
                    match result {
                        Ok(level) => self.enter_play(level, id, name, kept),
                        // T02-049: what the game before left could not be used: the level is loaded whole.
                        Err(e) if kept.is_some() => {
                            tracing::warn!("{name} does not begin again, it is loaded: {e}");
                            self.sound.end_level(false);
                            self.phase = Some(Phase::Loading(Loading::start(
                                self.levels.clone(),
                                &id,
                                self.game.gameplay.difficulty,
                            )));
                        }
                        Err(e) => {
                            tracing::warn!("cannot load {name}: {e}");
                            if let Some(server) = &mut self.dedicated {
                                server.did_not_load(&id, &e.to_string());
                            }
                            if self.coop.as_ref().is_some_and(|c| c.is_client()) {
                                self.coop_leave = Some(format!("Cannot load {name}: {e}"));
                            }
                            let note = trouble::level_failure(&name, &id, &e);
                            // T09-913: the campaign's next level that cannot be read leaves the way back to it, "Continue".
                            if self.loads_the_campaigns_next_level() {
                                self.back_to_the_main_menu(Some(&note));
                            } else {
                                self.drop_pending_carry();
                                // T03-102: with the reason over the list; it was only in the log.
                                let mut picker = self.new_picker();
                                picker.set_note(&note);
                                self.phase = Some(Phase::Picking(picker));
                            }
                        }
                    }
                }
            }
            // T09-855: a host back at the level list keeps its players while it chooses.
            Some(Phase::Picking(_)) => {
                if let Some(coop) = &mut self.coop {
                    coop.idle();
                }
            }
            // T03-095: the world stands until the level is on the GPU.
            Some(Phase::Playing(playing)) if playing.entry.is_some() => {
                if let Some(coop) = &mut self.coop {
                    coop.idle();
                }
            }
            // T08-025e: a recording waits for nobody: it stands behind a screen, as a game played alone does.
            Some(Phase::Playing(_))
                if (standing || self.state.scene != Scene::Playing)
                    && self.coop.as_ref().is_some_and(|c| c.is_recording()) =>
            {
                if standing {
                    self.hud.tick_netricsa(dt);
                }
            }
            // T08-069: in a co-op run no screen over the game stops the connection: the world goes on behind it for the
            // others (the player of this machine stands still), the snapshots keep coming in and the acknowledgements
            // go out. Without that a client was silent for the host's idle timeout and had to rejoin.
            Some(Phase::Playing(playing))
                if self.coop.is_some() && (standing || self.state.scene != Scene::Playing) =>
            {
                if standing {
                    self.hud.tick_netricsa(dt);
                }
                // T10-211: the picture goes on with the world, or a scene would be behind its voices when the screen closes.
                playing.animation_time += f64::from(dt);
                if let Some(coop) = &mut self.coop {
                    coop.modal_frame(&mut playing.session, dt);
                    if let Some(reason) = coop.ended() {
                        self.coop_leave = Some(reason);
                    }
                    follow_level = coop.level_to_follow();
                }
                // T09-853: the world goes on behind the screen, and is heard. The player holds no trigger, so no
                // weapon's loop goes on; with the pause menu up nothing else takes the fight's sounds.
                self.sound.hush_weapons(&mut playing.sounds);
                if let Some(coop) = &mut self.coop {
                    client_end = client_events(
                        &mut self.sound,
                        &mut self.hud,
                        &mut self.chat,
                        self.levels.vfs(),
                        playing,
                        coop,
                    );
                }
                // T09-855: the others go on shooting and picking up while this player reads.
                seats_fire(&mut self.sound, self.levels.vfs(), playing, dt);
                level_sounds(
                    &mut self.sound,
                    &mut self.hud,
                    &self.game.speech,
                    self.levels.vfs(),
                    playing,
                    dt,
                );
                // T10-196: the voices of the lines said meanwhile are heard (or wait with the sound), so the lines age
                // with them and are not left to show one after another on the way back; the flashes and pickups of the
                // time under the screen are dropped.
                drop(playing.session.take_player_hits());
                self.hud.under_a_screen(dt);
                if self.state.scene != Scene::Playing {
                    let fights = playing.session.take_combat_fx();
                    if let Some(vfs) = self.levels.vfs() {
                        let live: Vec<_> = playing.session.projectiles().views().collect();
                        self.sound.fight(&mut playing.sounds, vfs, &fights, &live);
                    }
                }
                // T09-913: a player who died while the page was open cannot reach the respawn through it. T10-211: nor is a scene
                // that a teammate set off watched, or skipped, from under it.
                let scene = playing.session.gameplay().current_camera().is_some();
                if standing && (scene || !playing.session.vitals().is_alive()) {
                    self.hud.close_netricsa();
                }
                // T09-913: the team may reach the exit, or the scripts end the campaign, while this host reads or has a
                // menu up: the level ends for everybody then, and the screens give way to its statistics.
                level_over = take_level_end(playing, &self.levels, dt);
            }
            // T10-008: the world stands while Netricsa's page or the console is open (as in the original, which pauses the
            // simulation then); T10-052: the page's own clock goes on, for its ring.
            Some(Phase::Playing(_)) if standing => self.hud.tick_netricsa(dt),
            Some(Phase::Playing(playing)) if self.state.scene == Scene::Playing => {
                // T09-817: the world's clock runs by the time commands' factor, the screen's own by the real
                // one; a step stays at most 0.1 s, as in the original.
                let mut step = Instant::now();
                let real_dt = dt;
                let dt = if time_factor == 1.0 {
                    dt
                } else {
                    (dt * time_factor).min(0.1)
                };
                // T10-097: the options' mouse smoothing.
                self.controls
                    .set_mouse_smoothing(self.game.gameplay.mouse_smoothing);
                // T10-107: "Reduce motion" keeps the view still when the level or a blow shakes it.
                playing
                    .session
                    .set_shake_strength(self.game.accessibility.motion_strength());
                // T09-891: the player's own options, as the original's profile gives them to his body.
                let own = &self.game.gameplay;
                playing.session.set_view_bobbing(own.view_bobbing);
                playing.session.set_auto_jump(own.auto_jump);
                if let Some(weapons) = playing.weapons.as_mut() {
                    weapons.set_auto_change(own.auto_weapon_change);
                }
                let each_hand = playing
                    .weapons
                    .as_ref()
                    .is_some_and(|w| w.fires_separately() && w.left_weapon().is_some())
                    && playing.session.vitals().is_alive()
                    && !playing.session.weapons_put_down()
                    && !playing.session.hands_busy();
                self.controls.set_flip_fire(crate::play_input::flips_fire(
                    own.flip_fire_buttons,
                    InHand::of(self.touch_prefs.enabled, self.pad_in_use),
                    each_hand,
                ));
                // T09-892: the switch that keeps Sam sprinting says where it stands.
                let may_sprint = playing.session.game_mode().rules().toggles().sprint_enabled;
                if let Some(on) = self.controls.take_sprint_switched(may_sprint) {
                    self.hud.sprint_always(on);
                }
                // T10-104: the accessibility options' hold-or-toggle modes.
                self.controls.set_hold_modes(
                    self.game.accessibility.crouch,
                    self.game.accessibility.sprint,
                );
                let mut input = self.controls.frame(dt);
                // T04-052: the options screen's mouse sensitivity and invert.
                input.look = options::scaled_look(input.look, &self.game.gameplay);
                // T08-025b: a recording has the player's keys, and what is in his hands.
                let recorded = self.coop.as_ref().and_then(|c| c.recorded_input());
                self.controls
                    .set_recorded_fire(recorded.map(crate::coop_tape::fire_of));
                if let Some(recorded) = &recorded {
                    if let Some(watch) = self.coop.as_mut().and_then(|c| c.watch()) {
                        watch.key(input.jump);
                    }
                    input = crate::coop_runtime::play_from_net(recorded);
                    if let Some(weapons) = playing.weapons.as_mut() {
                        let index = |n: u8| n.checked_sub(1).map(u16::from);
                        weapons.follow(index(recorded.weapon), index(recorded.left_weapon));
                    }
                }
                // T09-580: the player stands still while a cutscene camera is the view.
                playing.cutscene_lock.step(
                    playing.session.gameplay().current_camera().is_some(),
                    self.controls.fire_held() || self.controls.alt_fire_held(),
                );
                let input = playing.cutscene_lock.filter(input);
                // T08-040: a co-op run steps the session through the host or client loop instead.
                // T08-185: nobody hears what the watcher of a recording says or marks, and the hands in it are not theirs (T08-193).
                let watching = self.coop.as_ref().is_some_and(|c| c.is_recording());
                let mark = self.controls.take_ping() && !watching;
                // T10-014b: the chat: the key opens its line, what was typed goes out.
                let chat = self.controls.take_chat() && !watching;
                if self.coop.is_none() {
                    self.chat = Default::default();
                    self.team_roll = Default::default();
                } else if chat {
                    self.chat.open();
                    self.controls.release_all();
                    let_go_of_scope(&mut playing.sniper_zoom, self.game.accessibility.scope);
                }
                if let Some(text) = self.chat.take_said()
                    && let Some(coop) = &mut self.coop
                    && !coop.say(&mut playing.session, &text)
                {
                    self.chat.not_sent(self.hud.strings());
                }
                // T09-892: the reload key; a client's host does it to his copy of these weapons as well.
                if self.controls.take_reload()
                    && !watching
                    && playing.session.vitals().is_alive()
                    && !playing.session.hands_busy()
                    && playing.session.gameplay().current_camera().is_none()
                {
                    if let Some(weapons) = playing.weapons.as_mut() {
                        weapons.ask_reload();
                    }
                    if let Some(coop) = self.coop.as_mut().filter(|coop| coop.is_client()) {
                        coop.note_reload();
                    }
                }
                if let Some(coop) = &mut self.coop {
                    // T09-012: the mark key; the host works out what the player looks at.
                    if mark {
                        coop.note_ping();
                    }
                    // T08-043: a client's grenade is thrown by the host: the press goes with the input.
                    if coop.is_client() && self.controls.take_throw_grenade() && !watching {
                        // T08-070: the grenade leaves the hand at once; the host's replaces it.
                        let seq = if playing.session.gameplay().current_camera().is_none()
                            && let Some(vfs) = self.levels.vfs()
                            && let Some(weapons) = playing.weapons.as_ref()
                        {
                            playing
                                .session
                                .predict_hand_grenade(weapons.ammo(), false, vfs)
                                .unwrap_or(None)
                        } else {
                            None
                        };
                        if seq.is_some()
                            && let Some(weapons) = playing.weapons.as_mut()
                        {
                            weapons.mark_busy();
                        }
                        // T08-160: none in a scene, where the host's own key throws none either.
                        if playing.session.gameplay().current_camera().is_none() {
                            coop.note_grenade(seq.unwrap_or(0));
                        }
                    }
                    // T08-045: the host seat's inventory is the truth. The host tells its clients what its own
                    // player owns; a client's weapons and ammunition are overwritten from the snapshot, but the
                    // ammunition only once the fire keys have been up a moment (its own shots, not yet
                    // acknowledged, are not given back).
                    if coop.is_client() {
                        playing.ammo_quiet =
                            if self.controls.fire_held() || self.controls.alt_fire_held() {
                                0.0
                            } else {
                                playing.ammo_quiet + dt
                            };
                    } else if playing.session.seat_count() > 1 {
                        let local = playing.session.local_player();
                        let held = playing.weapons.as_ref().and_then(PlayerWeapons::current);
                        playing.session.set_held_weapon(local, held);
                        let left = playing
                            .weapons
                            .as_ref()
                            .and_then(PlayerWeapons::left_weapon);
                        playing.session.set_held_left_weapon(local, left);
                        if let Some(weapons) = &playing.weapons {
                            playing
                                .session
                                .set_seat_inventory(local, weapons.inventory_net());
                        }
                    }
                    // T08-092: the host's copy of this player's hands follows what he has chosen here.
                    if let Some(weapons) = &playing.weapons {
                        coop.note_weapons(weapons.chosen(), weapons.chosen_left());
                    }
                    coop.frame(&mut playing.session, &input, dt);
                    if let Some(local) = coop.client_slot()
                        && let Some(vfs) = self.levels.vfs()
                        && let Some(weapons) = playing.weapons.as_mut()
                        && let Some(host) = playing
                            .session
                            .replica_players()
                            .iter()
                            .find(|p| p.slot == local)
                    {
                        weapons.apply_replicated(
                            &host.inventory,
                            host.weapon,
                            // T09-038: a dead player fires nothing, whatever he holds down.
                            playing.ammo_quiet >= AMMO_QUIET || !host.alive,
                            &mut playing.weapon_cache,
                            vfs,
                        );
                    }
                    if let Some(reason) = coop.ended() {
                        self.coop_leave = Some(reason);
                    }
                    // T08-049: the host changed level (or restarted it): load it, the connection stays.
                    follow_level = coop.level_to_follow();
                    client_end = client_events(
                        &mut self.sound,
                        &mut self.hud,
                        &mut self.chat,
                        self.levels.vfs(),
                        playing,
                        coop,
                    )
                    .or(client_end);
                    let status = coop.status();
                    if status != self.coop_status {
                        tracing::info!("co-op: {status}");
                        if let Some(window) = &self.window {
                            window.set_title(&format!("SS2RS - co-op: {status}"));
                        }
                        self.coop_status = status;
                    }
                } else {
                    playing.session.update(&input, dt);
                }
                frame_stats::step(&mut self.stats, "simulation", &mut step);
                // T09-209: the world was put back to a chapter. Before the level's sounds, so that what the chapter's own
                // scripts say as it begins is not taken for old (T09-913).
                if drop_what_was_restored(playing, &mut self.hud, &mut self.sound) {
                    // T09-492: the player was booted again, and the view comes out of black.
                    self.hud.restart_fade();
                }
                level_sounds(
                    &mut self.sound,
                    &mut self.hud,
                    &self.game.speech,
                    self.levels.vfs(),
                    playing,
                    dt,
                );
                frame_stats::step(&mut self.stats, "the level's sounds", &mut step);
                // T10-003: the hits the player took, as the edge of the screen they came from.
                let combo = combo_option(self.combo_weapons, &self.state.settings);
                reboot_player(
                    playing,
                    self.levels.vfs(),
                    combo,
                    self.game.gameplay.prefers_third_person,
                    &mut self.sound,
                );
                // T09-209: a chapter has begun; a death gives back what is held now.
                if playing.session.checkpoint_wants_carry() && playing.weapons.is_some() {
                    let carry = carry_from_playing(playing);
                    playing.session.set_checkpoint_carry(carry);
                    // T09-577: the original saves as every chapter starts.
                    self.autosave_due = true;
                }
                // T09-835: and what the other players hold, each for himself.
                if playing.session.checkpoint_wants_team() {
                    let team = playing.seat_weapons.here();
                    playing.session.set_checkpoint_team(team);
                }
                let hits = playing.session.take_player_hits();
                if !hits.is_empty() {
                    let camera = playing.session.camera();
                    let (right, up, ahead) = (camera.right(), camera.up(), camera.forward());
                    for hit in hits {
                        let local = hit
                            .towards_source
                            .map(|d| [d.dot(right), d.dot(up), d.dot(ahead)]);
                        self.hud.hit(hit.amount, local);
                    }
                }
                // T09-054, T10-044: with lives on by default, a game over leaves the player dead with no
                // way to act. As in the original, the world goes on under "Game over / Please press
                // 'Esc'"; Esc opens the game-over screen's own choices (`App::pause`,
                // `App::continue_after_game_over`/`App::restart_level`) and the session itself is
                // left exactly as `update` left it.
                // T08-162: not on a server, whose HUD is never drawn and so never shows it: it said this 60 times a second.
                if playing.session.game_over()
                    && !self.hud.shows_game_over()
                    && self.dedicated.is_none()
                {
                    // T09-050: the running stats (kills, play time, score) at the moment the
                    // game ended — reachable today only through this log line, the stats
                    // record's own documented purpose (`PlaySession::stats` module docs).
                    let stats = playing.session.stats();
                    tracing::info!(
                        kills = stats.kills,
                        score = stats.score,
                        time = stats.time,
                        "game over: no lives left; showing the game-over message"
                    );
                }
                playing.animation_time += f64::from(dt);

                // T09-025b, T09-020g: the level's exit or the campaign's end, taken once (also under a menu: below).
                if let Some(over) = take_level_end(playing, &self.levels, dt) {
                    self.finish_level(over);
                    return;
                }

                // T09-035: every projectile `session.update` just stepped that exploded this
                // frame (there are no puppets yet, so only against the level's own walls).
                for explosion in playing.session.last_explosions() {
                    // Not `info`: a fight wrote ten lines a second into a server's log.
                    tracing::debug!(
                        position = ?explosion.position,
                        direct_damage = explosion.direct_damage,
                        area_damage = explosion.area_damage,
                        "projectile exploded"
                    );
                }

                // T09-036: step the current weapon's own machine — bring-up/put-down included,
                // not just idle/firing — with this frame's held fire key. T09-035: a `Fired`
                // event turns into real hitscan rays or a real projectile, through the session's
                // own `fire_weapon_shot` (no rendering yet beyond logging, module docs of
                // `ss2_game::weapon_fire` — there is no GPU debug-draw pass to put a marker on
                // yet, `docs/DEBUG_DRAW.md`; see T09-035's own follow-up task for the visuals).
                // T09-162: in a ride the fire key shoots the ride's guns (`PlayInput::fire`).
                // T09-158: with a prop in hand it throws the prop (`PlayInput::fire` again).
                let alive = playing.session.vitals().is_alive();
                let fire_held = self.controls.fire_held()
                    && playing.cutscene_lock.fire_allowed()
                    && alive
                    && !playing.session.weapons_put_down()
                    && !playing.session.hands_busy();
                // T09-015: the sniper zoom ramps while zoomed and ends with the weapon (a switch away
                // puts it down: `weapon-view.md` section 6), and the session applies what it says.
                let holds_sniper = !playing.session.weapons_put_down()
                    && playing
                        .weapons
                        .as_ref()
                        .is_some_and(PlayerWeapons::may_zoom);
                if let Some(zoom) = playing.sniper_zoom.as_mut() {
                    // T10-020b: and with its holder.
                    if !holds_sniper || !playing.session.vitals().is_alive() {
                        zoom.deactivate();
                    }
                    zoom.step(dt);
                    playing
                        .session
                        .set_sniper_zoom(zoom.fov_multiplier(), zoom.damage_scale());
                }
                // T09-015m: the zoom sound starts once the zoom has run to its end and stops with the zoom.
                let zoom_full = playing
                    .sniper_zoom
                    .as_ref()
                    .is_some_and(SniperZoom::at_full_zoom);
                if let Some(vfs) = self.levels.vfs() {
                    self.sound.sniper_zoom(&mut playing.sounds, vfs, zoom_full);
                }
                // T09-240: the options' "Auto aim" (local to this player; a client tells its host, T08-092).
                playing
                    .session
                    .set_auto_aiming(self.game.gameplay.auto_aiming);
                // T09-236: the shot and the marker bend by what the two hands hold.
                playing
                    .session
                    .set_auto_aim_hands(playing.weapons.as_ref().is_some_and(|w| {
                        ss2_game::auto_aim::hands_support(w.current(), w.left_weapon())
                    }));
                if let Some(vfs) = self.levels.vfs()
                    && let Some(weapons) = playing.weapons.as_mut()
                {
                    weapons.bar_dual_wielding(dual_barred(
                        &playing.session,
                        playing.sniper_zoom.as_ref(),
                    ));
                    let on_the_pad = self
                        .pad_combo
                        .chooses(self.clock, self.controls.toggle_dual_held());
                    weapons.hold_choose_left(self.controls.choose_left_held() || on_the_pad);
                    // T03-105: refused (a busy hand, one weapon only): the switch does not stay on for nothing.
                    if !weapons.choosing_left() {
                        self.controls.set_touch_choose_left(false);
                    }
                    self.hud.set_choosing_left(weapons.choosing_left());
                    weapons.set_alt_trigger(
                        self.controls.alt_fire_held()
                            && playing.cutscene_lock.fire_allowed()
                            && alive
                            && !playing.session.weapons_put_down()
                            && !playing.session.hands_busy(),
                    );
                    // T09-774: enemy multiplier and infinite ammunition.
                    playing.session.sync_weapon_rules(weapons);
                    // T09-819: a ride puts the weapons down and they come up again after it.
                    let riding = playing.session.weapons_put_down();
                    let mut events = weapons.set_riding(riding, &mut playing.weapon_cache, vfs);
                    if !alive {
                        events.extend(weapons.drop_charges());
                    }
                    events.extend(weapons.step(dt, fire_held, &mut playing.weapon_cache, vfs));
                    let time = playing.animation_time as f32;
                    for event in events {
                        // T09-015g: the sounds no animation event names (the saw's).
                        self.sound.weapon_event(&mut playing.sounds, vfs, &event);
                        // T09-015: the Serious Bomb's fuse ran out: everything that lives dies.
                        if let InventoryEvent::Weapon {
                            event: WeaponEvent::FuseBurned,
                            ..
                        } = event
                        {
                            let killed = playing.session.explode_serious_bomb();
                            tracing::info!(killed, "the Serious Bomb went off");
                            // T09-015k: the view whites out (`ggp_fSeriousBombGlarePeriod`).
                            playing.bomb_glare = Some((playing.first_use.glare(), 0.0, 1.0));
                            // T08-048: the other players see the white-out of this bomb too, at half strength.
                            if playing.session.seat_count() > 1 {
                                let local = playing.session.local_player();
                                ss2_game::play::coop_replication::queue_event(
                                    &mut playing.session,
                                    &ss2_game::play::coop_replication::NetEvent::BombExploded {
                                        slot: local,
                                    },
                                );
                            }
                            continue;
                        }
                        // T09-730: and so does the one the view behind him shows.
                        match event {
                            InventoryEvent::Weapon {
                                event: WeaponEvent::BeamStarted,
                                ..
                            } => playing.player_body.beam_switched(false, true, time),
                            InventoryEvent::Weapon {
                                event: WeaponEvent::BeamStopped { .. },
                                ..
                            } => playing.player_body.beam_switched(false, false, time),
                            InventoryEvent::Left {
                                event: WeaponEvent::BeamStarted,
                                ..
                            } => playing.player_body.beam_switched(true, true, time),
                            InventoryEvent::Left {
                                event: WeaponEvent::BeamStopped { .. },
                                ..
                            } => playing.player_body.beam_switched(true, false, time),
                            _ => {}
                        }
                        // T09-156: the beam gun's beam on screen starts and stops with the beam.
                        match event {
                            InventoryEvent::Weapon {
                                event: WeaponEvent::BeamStarted,
                                ..
                            } => playing.muzzle.beam_started(time),
                            InventoryEvent::Left {
                                event: WeaponEvent::BeamStarted,
                                ..
                            } => playing.left_muzzle.beam_started(time),
                            InventoryEvent::Weapon {
                                event: WeaponEvent::BeamStopped { .. },
                                ..
                            } => playing.muzzle.beam_stopped(),
                            InventoryEvent::Left {
                                event: WeaponEvent::BeamStopped { .. },
                                ..
                            } => playing.left_muzzle.beam_stopped(),
                            _ => {}
                        }
                        let shot = match event {
                            InventoryEvent::Weapon {
                                weapon,
                                event: WeaponEvent::Fired { count, fire_power },
                            } => Some((Hand::Right, weapon, count, fire_power)),
                            InventoryEvent::Left {
                                weapon,
                                event: WeaponEvent::Fired { count, fire_power },
                            } => Some((Hand::Left, weapon, count, fire_power)),
                            _ => None,
                        };
                        if let Some((hand, weapon, count, fire_power)) = shot {
                            // T08-175: a host's guests hear and see the shot when it is fired.
                            let me = playing.session.local_player();
                            playing.session.coop_note_shot(me, weapon);
                            if self.fight_log.fired(hand == Hand::Left, weapon) {
                                tracing::info!(weapon, count, fire_power, ?hand, "weapon fired");
                            } else {
                                tracing::debug!(weapon, count, fire_power, ?hand, "weapon fired");
                            }
                            // T09-480: the shot's clip is stretched to its recoil duration.
                            let recoil = playing
                                .weapon_cache
                                .get(vfs, weapon)
                                .map_or(0.0, |d| recoil_duration(&d.timing, fire_power));
                            let sounds = &mut playing.sounds;
                            self.sound
                                .weapon_fired(sounds, vfs, hand, weapon, count, recoil);
                            let (vm, muzzle) = match hand {
                                Hand::Right => (playing.viewmodel.as_mut(), &mut playing.muzzle),
                                Hand::Left => {
                                    (playing.left_viewmodel.as_mut(), &mut playing.left_muzzle)
                                }
                            };
                            // T09-192: a projectile leaves from this hand's barrel.
                            let mut barrel = None;
                            if let Some(vm) = vm {
                                vm.note_fired(time, recoil);
                                // T04-050: what the shot shows at the muzzle.
                                let view = playing.session.view();
                                let posed = Posed { model: vm, view };
                                muzzle.fired(&posed, time);
                                // T09-223: behind him, the weapon in his hand flashes too (none
                                // in a ride: his hands are empty there, T09-169).
                                if !playing.session.weapons_put_down() {
                                    playing.player_body.fired(
                                        hand == Hand::Left,
                                        posed.shots().flash_slots(),
                                        time,
                                    );
                                }
                                barrel = posed.barrel_offset(time);
                            }
                            match playing.session.fire_weapon_shot_from(
                                weapon,
                                fire_power,
                                count,
                                barrel,
                                false,
                                vfs,
                                &mut [],
                            ) {
                                Ok(outcome) => {
                                    // T09-156: the beam on screen is as long as the damage ray.
                                    if let Some(tick) = outcome.beams.last() {
                                        match hand {
                                            Hand::Right => playing.muzzle.beam_length(tick.length),
                                            Hand::Left => {
                                                playing.left_muzzle.beam_length(tick.length);
                                            }
                                        }
                                    }
                                    for hit in &outcome.hitscan {
                                        tracing::debug!(
                                            weapon,
                                            pellet = hit.pellet,
                                            point = ?hit.point,
                                            hit_target = hit.target.is_some(),
                                            "hitscan pellet"
                                        );
                                    }
                                    if !outcome.spawned.is_empty() {
                                        tracing::debug!(
                                            weapon,
                                            spawned = outcome.spawned.len(),
                                            "projectile(s) launched"
                                        );
                                    }
                                }
                                Err(e) => {
                                    tracing::warn!(weapon, error = %e, "weapon could not fire");
                                }
                            }
                        }
                    }
                }

                seats_fire(&mut self.sound, self.levels.vfs(), playing, dt);

                // T09-206: the hand grenade button throws one, beside the weapon in hand. Taken even
                // when nothing can be thrown, so that a press is not kept for later.
                if self.controls.take_throw_grenade()
                    && playing.session.gameplay().current_camera().is_none()
                    && let Some(vfs) = self.levels.vfs()
                    && let Some(weapons) = playing.weapons.as_mut()
                {
                    match playing
                        .session
                        .throw_hand_grenade(weapons.ammo_mut(), false, vfs)
                    {
                        // Whoever throws is not bored.
                        Ok(Some(_)) => weapons.mark_busy(),
                        Ok(None) => {}
                        Err(e) => tracing::warn!(error = %e, "no hand grenade to throw"),
                    }
                }

                // T09-016: items touched this frame — health/armour/treasure/life/power-up/key
                // grant on the spot; an ammunition or weapon pickup only once `playing.weapons`
                // is `Some` (`ss2_game::items` module docs: a session has no `PlayerWeapons` of
                // its own to grant those into).
                let picked = if self.dedicated.is_some() {
                    Vec::new()
                } else {
                    playing.session.collect_pickups(playing.weapons.as_mut())
                };
                for picked in picked {
                    tracing::info!(effect = ?picked.effect, score = picked.score, "item picked up");
                    self.hud.picked(&picked.effect, picked.full);
                }
                // T10-099: every life added, by a pickup or by score, in a game that counts lives.
                let mode = playing.session.game_mode_mut();
                if mode.take_lives_added() > 0 && mode.lives_left().is_some() {
                    let by_score = mode.last_life_by_score();
                    self.hud.extra_life(by_score);
                    self.sound.extra_life(&mut playing.sounds, by_score);
                }
                frame_stats::step(&mut self.stats, "weapons and pickups", &mut step);
                // T10-003: what the HUD shows this frame, read once here (the shake of a changed number
                // starts from it) and drawn by `App::redraw`.
                let aspect = self.window.as_ref().map_or(4.0 / 3.0, |w| {
                    let (w, h) = w.size();
                    w as f32 / (h.max(1) as f32)
                });
                let camera = options::with_fov(
                    playing.session.rendered_camera(aspect),
                    aspect,
                    self.game.video.fov,
                );
                // T08-044: the `net_graph` overlay's figures.
                if self.dev.net_graph_on() {
                    let lines = self
                        .coop
                        .as_ref()
                        .map(|c| c.net_lines(&playing.session))
                        .unwrap_or_default();
                    self.dev.set_net_lines(lines);
                }
                // T08-044: the other players' names above their heads (a co-op run only).
                self.name_tags.clear();
                if self.coop.is_some() {
                    let others: Vec<_> = other_seats(&playing.session)
                        .into_iter()
                        .filter_map(|slot| {
                            let info = playing.session.player_info(slot)?;
                            if !info.alive {
                                return None;
                            }
                            let name = playing.session.player_name(slot)?.to_owned();
                            // Over the body as it is drawn, between two ticks of a host (T08-186).
                            let feet = playing.session.as_seat(slot, |s| s.body_placement().0);
                            let feet = feet.unwrap_or(info.feet);
                            Some((name, feet, info.crouched, info.health))
                        })
                        .collect();
                    self.name_tags = crate::name_tags::name_tags(&camera, aspect, &others);
                }
                // T10-014b: what was said, on a host.
                for (slot, text) in playing.session.take_chat() {
                    if let Some(server) = &mut self.dedicated {
                        server.heard(slot, &text);
                    }
                    let name = playing.session.player_name(slot).unwrap_or("");
                    self.chat.heard(name, &text);
                    self.sound.menu_sound(crate::menu_view::CHAT_SOUND);
                }
                // T10-041: who joined and who left, on every machine.
                if self.coop.is_some() {
                    let team = playing.session.team();
                    for line in self.team_roll.update(self.hud.strings(), team) {
                        self.chat.note(&line);
                        self.sound.menu_sound(crate::menu_view::CHAT_SOUND);
                    }
                }
                // The keyboard on the screen, a finger's or a pad's, needs the lower part of the picture.
                let keyboard = self.touch_prefs.enabled || (self.pad_in_use && self.chat.is_open());
                self.chat.set_touch(keyboard);
                self.chat.update(real_dt);
                // T09-012: the places the team marked, on a host.
                for ping in playing.session.take_pings() {
                    let name = playing.session.player_name(ping.slot).unwrap_or("");
                    playing.ping_marks.add(ping.slot, name, ping.at, ping.enemy);
                    self.sound.menu_sound(crate::menu_view::MOVE_SOUND);
                }
                playing.ping_marks.update(dt, &camera, aspect);
                // T09-775: the team's deaths, and the life the host gave the team.
                if let Some(coop) = self.coop.as_ref() {
                    let session = &playing.session;
                    let seats: Vec<_> = session
                        .seated()
                        .into_iter()
                        .filter_map(|slot| {
                            let alive = session.player_info(slot)?.alive;
                            Some((slot, alive))
                        })
                        .collect();
                    // T10-077: a client is told of each death with its cause (`NetEvent::PlayerDied`).
                    for slot in playing.team_notes.update(real_dt, seats) {
                        if !coop.is_client() {
                            let cause = session.death_cause(slot);
                            let name = |s| session.player_name(s);
                            let line = crate::team_notes::death_line(
                                self.hud.strings(),
                                slot,
                                cause,
                                name,
                            );
                            playing.team_notes.tell(line);
                        }
                    }
                    let lives = session.game_mode().lives_left();
                    if playing.team_notes.extra_life(lives) && coop.is_client() {
                        self.hud.extra_life(false);
                        self.sound.extra_life(&mut playing.sounds, false);
                    }
                }
                // T09-883: a server has no screen, and the rest of this frame only works out what one shows.
                if self.dedicated.is_some() {
                    frame_stats::step(&mut self.stats, "the team's news", &mut step);
                    return;
                }
                // T08-061 begin: whom a dead co-op player watches, and the keys that switch.
                let hand = InHand::of(self.touch_prefs.enabled, self.pad_in_use);
                self.spectating = playing
                    .session
                    .spectated_slot()
                    .filter(|_| self.coop.is_some())
                    .and_then(|slot| {
                        let keys = self.controls.keys();
                        crate::spectate_hud::lines(
                            playing.session.out_of_lives_in_team(),
                            playing.session.player_name(slot),
                            &keys.prompt_name(controls::ALT_FIRE, hand, "Mouse Button 2"),
                            &keys.prompt_name(controls::JUMP, hand, "Space"),
                        )
                    });
                // T08-061 end.
                // T08-048: the scoreboard, while its key is held in a co-op run.
                self.scoreboard.clear();
                if let Some(coop) = self.coop.as_ref()
                    && self.controls.scoreboard_held()
                {
                    // T08-062: ping and loss per seat.
                    let mut rows = coop_flow::rows_of(coop, &playing.session);
                    if !self.coop_ux.prefs.scoreboard_ping_on() {
                        // T10-012b: the Network page's "Ping and loss in scoreboard" is off.
                        for row in &mut rows {
                            row.ping_us = None;
                            row.loss_permille = None;
                        }
                    }
                    self.scoreboard = crate::scoreboard::sorted(rows);
                }
                let aimed = playing
                    .session
                    .vitals()
                    .is_alive()
                    .then(|| playing.session.aimed_puppet(&camera))
                    .flatten();
                // T09-236: the ring is on the puppet auto-aim has chosen (the one under the
                // crosshair, or the nearest one the shot would bend towards).
                let marker = playing
                    .session
                    .auto_aimed()
                    .and_then(|a| hud_view::target_marker(&camera, aspect, &a));
                self.hud.set_target(marker);
                self.hud
                    .set_scope(scope_of(playing, aimed.as_ref(), &camera));
                // T09-015k: the Serious Bomb's white-out ages with play time and ends with its period.
                if let Some((_, age, _)) = playing.bomb_glare.as_mut() {
                    *age += dt;
                }
                let glare = playing
                    .bomb_glare
                    .as_ref()
                    .and_then(|(glare, age, scale)| bomb_glare_shown(glare, *age, *scale));
                if glare.is_none() {
                    playing.bomb_glare = None;
                }
                self.hud.set_glare(glare);
                // T09-092: the beacon's and the objectives' markers after the Use key, and Netricsa's icon.
                let since_use = playing.session.since_use();
                let way_markers = playing.session.gameplay().way_markers();
                let way_marks = hud_view::way_marks(&camera, aspect, since_use, &way_markers);
                self.hud
                    .set_way_marks(way_marks, ss2_game::way_markers::pulse(since_use));
                // T09-817: the bars over the mini-bosses, where no wall hides them.
                let bars = playing.session.mini_boss_bars(camera.position);
                self.hud
                    .set_world_bars(hud_view::world_bars(&camera, aspect, &bars));
                // T09-291: the radar, where the game option puts it (off unless chosen).
                let gameplay = &self.game.gameplay;
                let radar = radar_of(
                    playing,
                    gameplay.puppet_radar,
                    gameplay.puppet_radar_offset,
                    &camera,
                );
                self.hud.set_radar(radar);
                let player = ss2_game::entities::player_entity_id(playing.session.local_slot());
                let netricsa = playing.session.gameplay().netricsa_icon_shown(player);
                self.hud.set_netricsa(
                    netricsa,
                    self.game
                        .speech
                        .subtitles_of(ss2_game::entities::Speaker::Netricsa),
                );
                let vertical = self.state.settings.vertical_weapons_list;
                let mut state = hud_state_of(
                    playing,
                    self.levels.vfs(),
                    aimed.as_ref(),
                    vertical,
                    &self.crosshair,
                );
                // T10-218: the sight of a ride is as large as what it rests on is near (what a player rides has no body for the ray
                // to meet, though the camera may hang behind it).
                if let Some(sight) = state.crosshair.as_mut().filter(|c| c.index == RIDE_SIGHT) {
                    let distance = playing.session.view_ray_distance(&camera);
                    sight.size = self.hud.ride_sight_size(distance);
                }
                // T09-191's health colour of the crosshair, in the player's status colours (T10-010b).
                if aimed.is_some()
                    && let Some(crosshair) = &mut state.crosshair
                {
                    let palette = hud_view::status_palette(&self.game.accessibility);
                    crosshair.color = hud_view::status_color(crosshair.color, palette);
                }
                // T06-012b, T10-010b: the options' flashes, subtitles, text size, contrast and status colours.
                self.hud.set_accessibility(&self.game.accessibility);
                self.hud.update(real_dt, &state);
                let gameplay = playing.session.gameplay();
                self.hud.set_boss(
                    gameplay.boss_bar(),
                    gameplay.boss_params_path(),
                    self.levels.vfs(),
                );
                self.hud.set_boss_invulnerable(gameplay.boss_invulnerable());
                // T09-169: "press to use" over a ride the player can get into.
                // T09-177: and "The door is locked" over a locked door.
                let use_key = self.controls.keys().prompt_name(controls::USE, hand, "E");
                // T09-176: "press to take" over a prop, T09-167: "press to use" over anything else usable.
                let use_prompt = || {
                    let strings = self.hud.strings();
                    Some(match playing.session.use_prompt()? {
                        UsePrompt::Ride { tilted: true } => hud_view::fix_prompt(strings, &use_key),
                        UsePrompt::Ride { .. } => hud_view::ride_prompt(strings, &use_key),
                        UsePrompt::Take => hud_view::take_prompt(strings, &use_key),
                        UsePrompt::Use => hud_view::use_prompt(strings, &use_key),
                        UsePrompt::Locked => hud_view::door_locked_prompt(strings),
                    })
                };
                // T10-021: over a cutscene's shot only the key that skips it.
                let camera = playing.session.gameplay().current_camera();
                let hint = playing
                    .skip_hint
                    .step(dt, camera.is_some_and(|c| c.user_break));
                // T08-171: that somebody wants to skip it is told to everybody.
                let votes = (self.coop.as_ref())
                    .and_then(|coop| coop.notice())
                    .filter(|n| n.what == crate::coop_showing::What::Scene && n.have > 0);
                let prompt = if let (Some(votes), Some(_)) = (votes, &camera) {
                    let key = (hand != InHand::Finger).then(|| {
                        let keys = self.controls.keys();
                        keys.prompt_name(controls::FIRE, hand, "Mouse Button 1")
                    });
                    let strings = self.hud.strings();
                    Some(hud_view::scene_votes(
                        strings,
                        votes.have,
                        votes.need,
                        key.as_deref(),
                    ))
                } else if camera.is_some() {
                    hint.map(|by| {
                        if by == InHand::Finger {
                            return hud_view::tap_to_skip_prompt(self.hud.strings());
                        }
                        let keys = self.controls.keys();
                        let key = keys.prompt_name(controls::FIRE, by, "Mouse Button 1");
                        hud_view::skip_prompt(self.hud.strings(), &key)
                    })
                } else {
                    use_prompt()
                };
                self.hud.set_prompt(prompt);
                playing.hud_state = state;
                frame_stats::step(&mut self.stats, "aim and HUD state", &mut step);
            }
            _ => {}
        }
        // T10-196: a co-op level goes on behind Netricsa's page, which is kept up to date.
        if standing {
            self.refresh_netricsa_in_co_op();
        }
        if let Some(over) = level_over {
            self.finish_level(over);
            return;
        }
        if let Some(level) = follow_level {
            tracing::info!(%level, "co-op: following the host to its level");
            self.start_loading(&level);
        }
        if let Some(movie) = client_end {
            self.leave_level(None);
            self.campaign_of_host = true;
            self.level_over(None, Some(movie));
        }
    }

    fn redraw(&mut self) {
        profiling::profile_scope!("redraw");
        if self.demo.is_some() {
            self.redraw_demo();
            return;
        }
        let mut world = None;
        // The fog where the camera is (RFC 0013 amendment 4); none outside a level.
        let mut fog = None;
        let mut loading_shown = false;
        let mut movie_shown = false;
        // The blooms where the camera is (RFC 0013 amendment 6); none outside a level.
        let mut blooms = Vec::new();
        // T09-039: this frame's debug lines (live-projectile crosses and fading impact marks);
        // empty outside `Playing`, which also clears whatever the renderer drew last.
        let mut debug_lines = Vec::new();
        // T11-005: asked before the level is borrowed below.
        let developer = self.developer_on();
        self.dev.set_labels(DrawList::default());
        // T10-047: the original's menus, once their pictures and fonts are read.
        if let (Some(renderer), Some(vfs)) = (self.renderer.as_mut(), self.levels.vfs()) {
            if self.menu_view.is_fresh()
                && std::env::var_os(crate::hud_assets::KEEP_IMAGE_PIXELS_ENV).is_none()
                && let Some(shared) = self.levels.shared_vfs()
            {
                // T03-110: the interface's pictures are read from the install again for a new device, not kept in memory.
                renderer.set_image_reloader(Some(Arc::new(move |name: &str| {
                    crate::hud_assets::reread_image(shared.as_ref(), name)
                })));
            }
            self.menu_view.load(renderer, vfs);
            self.menu.set_original(self.menu_view.ready());
        }
        let window_now = self.window.as_ref().map_or((1280, 720), |w| w.size());
        // T03-071: the screens keep clear of a notch (the HUD has its own insets, in pixels).
        let covered = self
            .window
            .as_ref()
            .map_or_else(SafeInsets::default, PlatformWindow::safe_insets);
        let covered = ss2_ui::hud::Insets {
            left: covered.left,
            top: covered.top,
            right: covered.right,
            bottom: covered.bottom,
        };
        crate::set_ui_insets(covered);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_ui_insets(covered);
        }
        self.menu_view.set_window(window_now);
        self.sync_finger();
        self.show_device();
        self.menu_view.set_accessibility(&self.game.accessibility);
        // T10-057b: the display's scale factor sets the smallest text, wherever it is drawn.
        // Not on a phone: it reports 2.5 to 3.5, and nobody has looked at lines that tall on its small canvas.
        let dpi = match &self.window {
            Some(window) if !cfg!(target_os = "android") => window.scale_factor(),
            _ => 1.0,
        };
        self.menu_view.set_system_scale(dpi, window_now);
        self.hud.set_system_scale(dpi);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_system_scale(dpi);
        }
        // T03-095: a level just loaded goes to the GPU a few steps a frame.
        let entering = if self.is_playing() && self.wizard.is_none() {
            let visible =
                crate::window_metrics(window_now.0, window_now.1).map(|m| m.visible_area());
            match self.enter_step(visible) {
                Ok(more) => more,
                // T04-157: a card without room for the level is not a card that stopped.
                Err(e) if trouble::is_no_room(&e) => {
                    self.leave_for_lack_of_room(&e);
                    return;
                }
                Err(e) => {
                    // T03-101: the upload after a rebuilt device is where a graphics card that is out of memory shows.
                    self.stop_for_graphics(&e);
                    return;
                }
            }
        } else {
            false
        };
        // Whether the frame of `menu_view` is this frame's picture.
        let mut skinned = false;
        let menu_time = self.clock.as_secs_f32();
        let clear = match (self.state.scene, &mut self.phase) {
            _ if self.wizard.is_some() => {
                if let Some(wizard) = &self.wizard {
                    wizard.draw_into(&mut self.draw_list);
                }
                theme::BACKGROUND
            }
            _ if self.movie.is_some() => {
                // The story movie fills the window; its frame is built as it plays.
                movie_shown = true;
                Color([0.0, 0.0, 0.0, 1.0])
            }
            (Scene::Menu, _) if self.coop_screen.is_some() => {
                self.draw_list.clear();
                self.poll_lan_games(); // T08-019b
                self.show_character();
                if let Some(screen) = &self.coop_screen {
                    screen.draw(&mut self.draw_list);
                    skinned = self.menu_view.build_coop(&screen.view(), menu_time);
                }
                if skinned {
                    let page = &self.coop_ux.page;
                    self.menu_view
                        .draw_over(|fonts, frame| page.draw(fonts, frame));
                }
                theme::BACKGROUND
            }
            _ if self.setup.is_some() => {
                self.draw_list.clear();
                if let Some(setup) = &self.setup {
                    // T10-190: the original's look draws the page itself; without it the list does.
                    skinned = self.menu_view.build_setup(&setup.screen.view(), menu_time);
                    if !skinned {
                        setup.screen.draw(&mut self.draw_list);
                        ss2_ui::own_text::say_list(self.hud.strings(), &mut self.draw_list);
                    }
                }
                theme::BACKGROUND
            }
            (Scene::Menu, _) if self.profile_screen.is_some() => {
                self.draw_list.clear();
                if let Some(screen) = &self.profile_screen {
                    screen.draw(&mut self.draw_list);
                    skinned = self.menu_view.build_profiles(&screen.view(), menu_time);
                }
                theme::BACKGROUND
            }
            (Scene::Menu, _) if self.slots.is_some() => {
                let mut list = std::mem::take(&mut self.draw_list);
                skinned = self.draw_slots(&mut list, menu_time);
                self.draw_list = list;
                theme::BACKGROUND
            }
            (Scene::Menu, _) => {
                self.menu.draw_into(&mut self.draw_list);
                skinned = self
                    .menu_view
                    .build_menu(&self.menu, &self.draw_list, menu_time);
                // T08-145: the pause menu hides the picture of the game, and the state of the connection with it ("Reconnecting
                // to the host...", "Lost the host"). Said over the menu, on a strip.
                if let Some(text) = self.menu_banner() {
                    let mut list = DrawList::default();
                    crate::coop_app::draw_banner(&mut list, &text, false);
                    if skinned {
                        self.menu_view.draw_over(|_, frame| {
                            frame.push_draw_list(&list);
                        });
                    } else {
                        self.draw_list.quads.append(&mut list.quads);
                        self.draw_list.texts.append(&mut list.texts);
                    }
                }
                theme::BACKGROUND
            }
            (Scene::Playing, _) if self.level_end.is_some() => {
                self.draw_list.clear();
                skinned = false;
                if let Some(end) = &self.level_end {
                    end.screen.draw(&mut self.draw_list);
                    skinned = self.menu_view.build_statistics(&end.screen);
                }
                theme::BACKGROUND
            }
            (Scene::Playing, Some(Phase::Picking(picker))) => {
                self.draw_list.clear();
                skinned = self.menu_view.build_levels(&picker.view(), menu_time);
                if !skinned {
                    picker.draw(&mut self.draw_list);
                    ss2_ui::own_text::say_list(self.hud.strings(), &mut self.draw_list);
                }
                theme::BACKGROUND
            }
            (Scene::Playing, Some(Phase::Loading(loading))) => {
                self.draw_list.clear();
                if let Some(renderer) = self.renderer.as_mut() {
                    self.loading_screen
                        .prepare(renderer, &self.levels, &loading.id);
                }
                let visible =
                    crate::window_metrics(window_now.0, window_now.1).map(|m| m.visible_area());
                let share = loading.displayed() * entry::READING_SHARE;
                self.loading_screen.build(
                    &loading.name,
                    share,
                    false,
                    &self.menu_view,
                    visible,
                    self.hud.strings(),
                );
                loading_shown = true;
                Color([0.0, 0.0, 0.0, 1.0])
            }
            (Scene::Playing, Some(Phase::Playing(_))) if entering => {
                self.draw_list.clear();
                loading_shown = true;
                Color([0.0, 0.0, 0.0, 1.0])
            }
            (Scene::Playing, Some(Phase::Playing(playing))) => {
                let mut step = Instant::now();
                // What the ticks of this frame left to show and to be heard of (below). T09-906: a tree shakes from the
                // frame it breaks in.
                let mut events = playing.session.take_combat_fx();
                if let Some(world) = playing.world.as_mut() {
                    let time = playing.animation_time as f32;
                    let sway = &mut world.scenery.sway;
                    sway.hear(playing.session.scene(), &events, time);
                }
                // T09-163: the scenery that has broken shows its next phase. Before the pool of animated meshes, which holds
                // what of it moves (T09-906).
                if let Some(renderer) = self.renderer.as_mut()
                    && let Some(world) = playing.world.as_mut()
                    && let Err(e) = scenery_render::show(
                        renderer,
                        playing.session.scene(),
                        world,
                        playing.session.gameplay(),
                        playing.session.camera().position,
                        playing.animation_time as f32,
                    )
                {
                    tracing::warn!(error = %e, "broken scenery not drawn");
                }
                frame_stats::step(&mut self.stats, "broken scenery", &mut step);
                // T09-040/T09-061: resolve and draw every living puppet's and still-in-the-world
                // item's own model, falling back to `debug_viz::draw_puppets`/`draw_items`'s box
                // for any left unresolved. Items never spawn mid-level (only ever lose members,
                // a pickup) and puppets placed at level load only ever lose members too (a
                // death) — but a spawner (T09-018, `GameplayWorld::think_spawners`) can also
                // *add* one mid-level, so "the alive count changed" below covers a birth exactly
                // the same way it already covered a death: either way the whole puppet part of
                // the skinned pool is rebuilt (dropping its draws) — never on an unchanged frame,
                // since the renderer's one skinned pool would otherwise be resent for nothing
                // every frame.
                if let Some(renderer) = self.renderer.as_mut()
                    && let Some(world) = &mut playing.world
                {
                    // T09-004: the rebuild trigger is now `(alive, corpses)`, not `alive` alone —
                    // a death moves a puppet from the first count to the second in the very same
                    // tick (so the corpse's own draw appears at once, module docs on
                    // `puppet_render::rebuild`), and `GameplayWorld::tick_corpses` dropping an
                    // expired corpse only ever changes the second.
                    // The roster serial, not the living count: a death and a spawn in one frame
                    // leave the count unchanged while the roster (and so the draws) is different.
                    let alive = playing.session.gameplay().roster_serial();
                    let corpses = playing.session.gameplay().corpses().count();
                    // T07-055: doors never spawn or despawn mid-level, so their own rebuild only
                    // has to run once — `!playing.door_built` forces exactly one extra pass
                    // through this same "the pool needs resending" branch, appending the doors
                    // right after the puppets into the very same one-skinned-pool resend
                    // (`door_render` module docs) instead of a second, separate `set_skinned`
                    // call that would just overwrite the puppets' own.
                    let others = other_seats(&playing.session);
                    // T04-164: somebody has another power-up now, or lost one, and looks it.
                    let changed = self.levels.vfs().is_some_and(|vfs| {
                        let looks = playing.puppet_cache.load_power_ups(renderer, vfs);
                        crate::power_up_look::tell_bodies(
                            looks,
                            &mut playing.session,
                            &mut playing.player_body,
                            &mut playing.seat_bodies,
                        )
                    });
                    if playing.puppet_alive_at_build != Some((alive, corpses))
                        || !playing.door_built
                        || world.scenery.sway.is_stale()
                        // T09-902: a parrot that beats his wings came or went.
                        || playing.item_cache.alive_stale(playing.session.gameplay())
                        || changed
                        || !playing.seat_bodies.keys().eq(others.iter())
                        // T09-009: somebody looks like somebody else now.
                        || playing.player_body.look_id()
                            != playing.session.player_look(playing.session.local_player())
                        || playing
                            .seat_bodies
                            .iter()
                            .any(|(s, b)| b.look_id() != playing.session.player_look(*s))
                        // T03-098: a body that a thread was reading is there now.
                        || playing.player_body.arrived(&playing.puppet_cache)
                        || playing
                            .seat_bodies
                            .values()
                            .any(|b| b.arrived(&playing.puppet_cache))
                    {
                        if let Some(vfs) = self.levels.vfs() {
                            let (mut draws, puppet_draws, puppet_report) = puppet_render::rebuild(
                                renderer,
                                vfs,
                                playing.session.gameplay(),
                                &mut playing.puppet_cache,
                                world.base_skinned.len(),
                                playing.animation_time as f32,
                            );
                            // T09-222: Sam's body, shown while the view is behind him.
                            let me = playing.session.local_player();
                            playing
                                .player_body
                                .wear(vfs, playing.session.player_look(me));
                            playing.player_body.add(
                                renderer,
                                vfs,
                                &mut playing.puppet_cache,
                                &mut draws,
                            );
                            // T08-041: and the bodies of the other players.
                            crate::puppet_render::keep_seats(&mut playing.seat_bodies, &others);
                            for (seat, body) in &mut playing.seat_bodies {
                                body.wear(vfs, playing.session.player_look(*seat));
                                body.add(renderer, vfs, &mut playing.puppet_cache, &mut draws);
                            }
                            let (door_batches, door_draws, door_report) = door_render::rebuild(
                                renderer,
                                vfs,
                                playing.session.gameplay_mut(),
                                &mut playing.door_cache,
                                &mut draws,
                                &mut playing.vis_things,
                            );
                            // T09-906: and the broken scenery that moves.
                            let sway = &mut world.scenery.sway;
                            sway.add(playing.session.scene(), &mut draws);
                            // T09-902: and the items whose model plays a clip.
                            playing.item_cache.add_alive(
                                playing.session.gameplay(),
                                &mut draws,
                                playing.animation_time,
                            );
                            match draws.send(renderer) {
                                Ok(()) => {
                                    // T03-104: the level's own stay as they are, but the first time they are as sent.
                                    if playing.puppet_alive_at_build.is_none() {
                                        playing.pose_memo.clear();
                                        if let Some(world) = playing.world.as_mut() {
                                            world.movers.resent();
                                        }
                                    }
                                    if playing.puppet_alive_at_build.is_none() {
                                        self.fight_log.begin();
                                    }
                                    let missing = |total: usize, resolved: usize| {
                                        total.saturating_sub(resolved)
                                    };
                                    if self.fight_log.bound(
                                        missing(puppet_report.total, puppet_report.resolved),
                                        missing(door_report.total, door_report.resolved),
                                    ) {
                                        tracing::info!(
                                            puppets = puppet_report.total,
                                            puppets_resolved = puppet_report.resolved,
                                            doors = door_report.total,
                                            doors_resolved = door_report.resolved,
                                            "puppet and door models bound"
                                        );
                                    }
                                    // The living go on with their clips; T09-324: one that just died fades into its death clip.
                                    let mut puppet_draws = puppet_draws;
                                    puppet_draws.carry_over(
                                        &playing.puppet_draws,
                                        playing.session.gameplay(),
                                        playing.animation_time as f32,
                                    );
                                    playing.puppet_draws = puppet_draws;
                                    playing.door_batches = door_batches;
                                    playing.door_draws = door_draws;
                                    if !playing.door_built {
                                        // T07-055: turn collision on now that doors are drawn —
                                        // `set_door_model_resolved` above already marked every
                                        // door that did *not* get a real model, so this never
                                        // blocks on one of those.
                                        playing.session.gameplay_mut().set_door_collision(true);
                                        playing.door_built = true;
                                    }
                                }
                                Err(e) => tracing::warn!(error = %e, "skinned pool not drawn"),
                            }
                        }
                        playing.puppet_alive_at_build = Some((alive, corpses));
                    }
                }
                frame_stats::step(&mut self.stats, "puppets and doors", &mut step);
                // T09-061: resolve every still-in-the-world item's own static model, falling back
                // to `debug_viz::draw_items`'s box for any left unresolved. Rebuilt into
                // `item_batches` when one is made, picked up or moves (T09-115), which
                // `pose_attachments` below draws after the level's own.
                if let Some(renderer) = self.renderer.as_mut() {
                    // T09-084: a prop that broke changes the draw as an item picked up does.
                    let items_left = (
                        playing.session.gameplay().item_count(),
                        playing.session.gameplay().props_revision(),
                        playing.session.gameplay().items_revision(),
                    );
                    if playing.item_count_at_build != Some(items_left) {
                        if let Some(vfs) = self.levels.vfs() {
                            let (batches, item_draws, report) = item_render::rebuild(
                                renderer,
                                vfs,
                                playing.session.gameplay(),
                                &mut playing.item_cache,
                                &mut playing.vis_things,
                            );
                            // Items on the move and props that swing rebuild every frame:
                            // say it only when an item comes or goes.
                            if playing.item_count_at_build.map(|b| b.0) != Some(items_left.0) {
                                tracing::info!(
                                    total = report.total,
                                    resolved = report.resolved,
                                    "item models bound"
                                );
                            }
                            playing.item_batches = batches.into();
                            playing.item_draws = item_draws;
                        }
                        playing.item_count_at_build = Some(items_left);
                    }
                }
                // T04-145: what is in the level at its start has been seen; what is made later is in no vis group.
                if playing.item_count_at_build.is_some()
                    && playing.door_built
                    && !playing.vis_things.is_sealed()
                {
                    playing.vis_things.seal();
                }
                frame_stats::step(&mut self.stats, "items", &mut step);
                if let Some(renderer) = self.renderer.as_mut()
                    && let Err(e) = pose_skinned_memo(
                        renderer,
                        playing.session.scene(),
                        playing.animation_time as f32,
                        &mut playing.pose_memo,
                    )
                {
                    tracing::warn!(error = %e, "animated placements not posed");
                }
                if let Some(renderer) = self.renderer.as_mut()
                    && let Some(world) = playing.world.as_mut()
                    && let Err(e) = world.scenery.sway.pose(
                        renderer,
                        playing.session.scene(),
                        playing.animation_time as f32,
                    )
                {
                    tracing::warn!(error = %e, "broken scenery not posed");
                }
                // T07-059: the placements a mover carries follow it (`mover_render` module docs).
                // T09-882: on a co-op host they are drawn on from the tick, as the player's view is.
                let host_ahead = self.coop.as_ref().and_then(|c| c.host_ahead());
                if let Some(world) = playing.world.as_mut() {
                    world.movers.ahead_of_tick(host_ahead);
                }
                if let Some(renderer) = self.renderer.as_mut()
                    && let Some(world) = playing.world.as_mut()
                    && let Err(e) = mover_render::pose(
                        renderer,
                        &mut world.movers,
                        playing.session.scene(),
                        playing.session.gameplay(),
                        playing.animation_time as f32,
                    )
                {
                    tracing::warn!(error = %e, "carried placements not posed");
                }
                // T09-106: a static model a level script animates shows its clip over its own pose.
                if let Some(renderer) = self.renderer.as_mut()
                    && let Some(world) = playing.world.as_ref()
                    && let Err(e) = playing.script_draw.pose_static(
                        renderer,
                        playing.session.scene(),
                        playing.session.gameplay(),
                        &world.movers,
                        playing.animation_time as f32,
                        &mut playing.pose_memo,
                    )
                {
                    tracing::warn!(error = %e, "script clips not posed");
                }
                if let Some(renderer) = self.renderer.as_mut()
                    && let Some(vfs) = self.levels.vfs()
                    && let Some(world) = playing.world.as_mut()
                {
                    // T06-068: what hangs on a model that broke or moved goes with it.
                    let gameplay = playing.session.gameplay();
                    let parents = &playing.session.scene().flare_parents;
                    let now = crate::diamond_glow::standing(&world.flares, parents, |serial| {
                        gameplay.hung_on_static(serial)
                    });
                    playing
                        .diamond_glow
                        .follow(renderer, &mut world.flares_shown, now);
                    playing.diamond_glow.update(
                        renderer,
                        vfs,
                        &world.flares_shown,
                        &playing.session.gameplay().diamond_flares(),
                        playing.animation_time as f32,
                    );
                }
                frame_stats::step(&mut self.stats, "scenery poses", &mut step);
                // The bodies are posed before what they hold and carry is put on their bones (T09-128).
                let posing = Instant::now();
                // T09-881: a co-op host's world steps in ticks, its bodies are drawn gliding from one to the next.
                playing
                    .puppet_draws
                    .glide_between_ticks(self.coop.as_ref().is_some_and(|c| c.is_host()));
                // T08-167: a guest's own vehicle goes with his steps, not with the host's snapshots.
                let own = playing.session.own_ride();
                playing.puppet_draws.glide_ride(own);
                {
                    profiling::profile_scope!("pose");
                    if let Some(renderer) = self.renderer.as_mut()
                        && let Err(e) = puppet_render::pose(
                            renderer,
                            &mut playing.puppet_draws,
                            &playing.puppet_cache,
                            playing.session.gameplay(),
                            &mut playing.script_draw.anims,
                            playing.animation_time as f32,
                        )
                    {
                        tracing::warn!(error = %e, "puppet models not posed");
                    }
                }
                frame_stats::lap(&mut self.stats, Stage::Pose, posing);
                frame_stats::step(&mut self.stats, "puppet poses", &mut step);
                // T09-317: the grab and the throw of a carried prop play on his body too.
                for term in playing.session.take_body_terms() {
                    playing.player_body.play_term(term);
                }
                // T09-222: Sam's body behind the view, and the weapons in his hands.
                if let Some(renderer) = self.renderer.as_mut()
                    && let Some(vfs) = self.levels.vfs()
                {
                    let hands = playing
                        .weapons
                        .as_ref()
                        .map_or((None, None), |w| (w.current(), w.left_weapon()));
                    // T03-109: one that is still being read is not in his hand yet.
                    let late = &playing.late_steps;
                    let here = |weapon: &u16| !late.coming_in_hand(*weapon);
                    let hands = (hands.0.filter(here), hands.1.filter(here));
                    // T09-169: in a ride he sits on its seat, whatever the view.
                    let posed = match playing.session.rider_pose() {
                        Some(pose) => playing.player_body.update_riding(
                            renderer,
                            &playing.puppet_cache,
                            &playing.puppet_draws,
                            &playing.session,
                            &pose,
                            playing.animation_time,
                        ),
                        None => playing.player_body.update(
                            renderer,
                            vfs,
                            &mut playing.puppet_cache,
                            &playing.session,
                            hands,
                            playing.animation_time,
                        ),
                    };
                    if let Err(e) = posed {
                        tracing::warn!(error = %e, "the player's body not posed");
                    }
                    // T08-041: the other players, each posed as itself.
                    for (slot, body) in &mut playing.seat_bodies {
                        let (held, left) = playing
                            .session
                            .player_info(*slot)
                            .map_or((None, None), |i| (i.held_weapon, i.held_left_weapon));
                        let cache = &mut playing.puppet_cache;
                        let draws = &playing.puppet_draws;
                        let time = playing.animation_time;
                        // T08-091: one in a ride sits on its seat.
                        let posed = playing.session.as_seat(*slot, |s| match s.rider_pose() {
                            Some(pose) => {
                                body.update_riding(renderer, cache, draws, s, &pose, time)
                            }
                            None => body.update(renderer, vfs, cache, s, (held, left), time),
                        });
                        if let Some(Err(e)) = posed {
                            tracing::warn!(error = %e, ?slot, "a player's body not posed");
                        }
                    }
                }
                frame_stats::step(&mut self.stats, "players' bodies", &mut step);
                // The puppets' held models (their weapons) go with the items as `extra` world
                // batches, posed on their bones every frame (`puppet_render::attachment_batches`).
                let mut held = puppet_render::attachment_batches(
                    &playing.puppet_draws,
                    &playing.puppet_cache,
                    playing.animation_time as f32,
                );
                // T09-214, T09-215: the tools in their hands (the neanderthals' clubs and shields,
                // what a script gave a Simba to throw, growing as it is drawn; a body's too).
                let gameplay = playing.session.gameplay();
                held.extend(puppet_render::tool_batches(
                    &playing.puppet_draws,
                    &playing.puppet_cache,
                    playing.animation_time as f32,
                    |id| gameplay.held_tools(id),
                ));
                // Nothing in his hands in a ride (T09-169).
                let hands_busy = playing.session.hands_busy() || playing.session.weapons_put_down();
                held.extend(
                    playing
                        .player_body
                        .tool_batches(&playing.puppet_cache, hands_busy),
                );
                for (slot, body) in &playing.seat_bodies {
                    let riding = playing.session.seat_weapons_put_down(*slot);
                    held.extend(body.tool_batches(&playing.puppet_cache, riding));
                }
                frame_stats::step(&mut self.stats, "held models", &mut step);
                // T04-056: the projectiles' bodies, their solid parts with the world too.
                let mut bodies = match (self.renderer.as_mut(), self.levels.vfs()) {
                    (Some(renderer), Some(vfs)) => playing.projectile_models.draw(
                        renderer,
                        vfs,
                        playing.session.projectiles().views(),
                    ),
                    _ => Bodies::default(),
                };
                frame_stats::step(&mut self.stats, "projectiles", &mut step);
                // T09-160: the pieces of broken models fly with the projectiles' bodies.
                if let (Some(renderer), Some(vfs)) = (self.renderer.as_mut(), self.levels.vfs()) {
                    let dt = (playing.animation_time - playing.debris_clock) as f32;
                    playing.debris_clock = playing.animation_time;
                    let gravity = playing.session.scene().gravity;
                    let world = playing.session.collision_world();
                    // T07-064: the pieces float or sink in the level's water.
                    let gameplay = playing.session.gameplay();
                    let water = |feet, height| gameplay.soak_at(feet, height);
                    playing.debris.set_limit(self.game.video.max_debris);
                    // T09-415: a force field in the level pushes the pieces.
                    playing.debris.push(gameplay, dt.min(0.1));
                    playing.debris.draw(
                        renderer,
                        vfs,
                        world,
                        &water,
                        gravity,
                        dt.min(0.1),
                        &mut bodies,
                    );
                    // T09-201: a piece that broke (hit hard, or its time was up) plays its
                    // model's destruction effects where it lay: this frame's events carry them.
                    for broke in playing.debris.take_broken() {
                        playing.session.gameplay_mut().note_debris_break(broke);
                    }
                }
                frame_stats::step(&mut self.stats, "debris", &mut step);
                // T07-055: a door with no animated build draws as a static batch too (in the
                // list of what moves, with the held weapons).
                // T09-273: the items that turn, posed at this frame's time.
                // T04-145: those in a vis group the eye is too far from are left out (not over a cutscene's shot, which
                // has a camera of its own: they all draw then).
                let mut vis_drawn = Vec::new();
                if !playing.item_draws.groups.is_empty()
                    && playing.session.gameplay().current_camera().is_none()
                    && let Some(renderer) = self.renderer.as_ref()
                {
                    let aspect = self.window.as_ref().map_or(4.0 / 3.0, |w| {
                        let (w, h) = w.size();
                        w as f32 / (h.max(1) as f32)
                    });
                    let eye = options::with_fov(
                        playing.session.rendered_camera(aspect),
                        aspect,
                        self.game.video.fov,
                    );
                    renderer.vis_groups_drawn(&eye, &mut vis_drawn);
                }
                // T09-902: the items whose model plays a clip, in the pool, posed and placed as the others turn.
                if let Some(renderer) = self.renderer.as_mut()
                    && let Err(e) = playing.item_cache.pose_alive(
                        renderer,
                        playing.session.gameplay(),
                        playing.animation_time,
                        &playing.item_draws.groups,
                        &vis_drawn,
                    )
                {
                    tracing::warn!(error = %e, "items that move not posed");
                }
                let mut moves = playing.item_cache.turning(
                    &playing.item_draws,
                    playing.animation_time,
                    &mut bodies.glass,
                    &vis_drawn,
                );
                // T04-087: the glass of all these goes to the refraction pass.
                bodies
                    .glass
                    .extend(playing.item_draws.glass.iter().cloned());
                if let Some(renderer) = self.renderer.as_mut()
                    && let Err(e) = renderer.set_moving_refraction(&bodies.glass)
                {
                    tracing::warn!(error = %e, "flying glass not sent");
                }
                moves.extend(playing.door_batches.iter().cloned());
                moves.extend(held);
                moves.extend(bodies.batches);
                if let Some(renderer) = self.renderer.as_mut()
                    && let Some(world) = &mut playing.world
                    && let Err(e) = pose_attachments(
                        renderer,
                        playing.session.scene(),
                        world,
                        &playing.item_batches,
                        moves,
                        playing.animation_time as f32,
                    )
                {
                    tracing::warn!(error = %e, "attachments not posed");
                }
                frame_stats::step(&mut self.stats, "moving models sent", &mut step);
                // T06-030: the sound events of the animations just posed.
                if let Some(vfs) = self.levels.vfs() {
                    let now = puppet_render::playing(
                        &playing.puppet_draws,
                        &playing.puppet_cache,
                        playing.session.gameplay(),
                        playing.animation_time as f32,
                    );
                    let foot = |id, slot: &str| {
                        puppet_render::slot_matrix(
                            &playing.puppet_draws,
                            &playing.puppet_cache,
                            id,
                            Some(slot),
                            playing.animation_time as f32,
                        )
                        .map(|m| m.w_axis.truncate())
                    };
                    let splashes = self.sound.animations(
                        &mut playing.sounds,
                        vfs,
                        &playing.session,
                        &foot,
                        now,
                    );
                    // T07-065: a puppet's wading steps splash like the player's.
                    for splash in splashes {
                        playing.session.add_combat_fx(splash);
                    }
                }
                frame_stats::step(&mut self.stats, "animation sounds", &mut step);
                // T07-055: every drawn, animated door's own pose follows its live
                // `DoorRuntime::openness` every frame, independent of the rebuild above.
                if let Some(renderer) = self.renderer.as_mut()
                    && let Err(e) = door_render::pose(
                        renderer,
                        &playing.door_draws,
                        &playing.door_cache,
                        playing.session.gameplay(),
                        self.coop
                            .as_ref()
                            .and_then(|c| c.host_ahead())
                            .map_or(0.0, |(_, ahead)| ahead),
                    )
                {
                    tracing::warn!(error = %e, "door models not posed");
                }
                frame_stats::step(&mut self.stats, "door poses", &mut step);
                if let Some(renderer) = self.renderer.as_mut() {
                    let generation = renderer.world_generation();
                    // T03-109: a weapon the level does not have is read by threads as he is given it, and is not in his
                    // hands until it is.
                    if let (Some(vfs), Some(weapons)) = (self.levels.vfs(), &playing.weapons) {
                        playing.late_steps.step(
                            renderer,
                            vfs,
                            &mut playing.puppet_cache,
                            &mut playing.weapon_cache,
                            &mut playing.viewmodels,
                        );
                        playing.late_steps.ask(weapons.owned(), &playing.viewmodels);
                    }
                    let late = &playing.late_steps;
                    let current = playing.weapons.as_ref().and_then(PlayerWeapons::current);
                    let current = current.filter(|weapon| !late.coming(*weapon));
                    let loaded_for = current.map(|w| (w, generation));
                    if current.is_some() && playing.viewmodel_loaded_for != loaded_for {
                        playing.viewmodel = current.and_then(|weapon| {
                            self.levels.vfs().and_then(|vfs| {
                                playing.viewmodels.get(renderer, vfs, weapon, false)
                            })
                        });
                        playing.viewmodel_loaded_for = loaded_for;
                        playing.muzzle.clear();
                    } else if current.is_none() {
                        playing.viewmodel = None;
                        playing.viewmodel_loaded_for = None;
                    }
                    // T09-037: and the left hand's.
                    let left = playing
                        .weapons
                        .as_ref()
                        .and_then(PlayerWeapons::left_weapon)
                        .filter(|weapon| !playing.late_steps.coming(*weapon));
                    let left_for = left.map(|w| (w, generation));
                    if playing.left_loaded_for != left_for {
                        playing.left_viewmodel = left.and_then(|weapon| {
                            self.levels
                                .vfs()
                                .and_then(|vfs| playing.viewmodels.get(renderer, vfs, weapon, true))
                        });
                        playing.left_loaded_for = left_for;
                        playing.left_muzzle.clear();
                    }
                    let view = playing.session.view();
                    // T04-070: the materials' modifiers run at the animation clock (scrolling waterfalls, the zap
                    // gun's pulsing nozzle).
                    renderer.set_animation_time(playing.animation_time);
                    // T09-155, T09-187: the weapon in view follows its machine and the charge.
                    if let Some(vm) = playing.viewmodel.as_mut()
                        && let Some(vfs) = self.levels.vfs()
                        && let Some(weapons) = playing.weapons.as_ref()
                        && let Some(state) = weapons.machine().map(|m| m.state())
                    {
                        let cache = &mut playing.weapon_cache;
                        let spin = weapons.spin_ratio(cache, vfs);
                        vm.set_state(state, spin, playing.animation_time as f32);
                        vm.set_charge(weapons.charge_clock(cache, vfs));
                        if let Some((kind, _)) = weapons.current().and_then(weapon_ammo) {
                            vm.set_rounds(
                                weapons.ammo().count(kind),
                                playing.animation_time as f32,
                            );
                        }
                    }
                    if let Some(vm) = playing.left_viewmodel.as_mut()
                        && let Some(vfs) = self.levels.vfs()
                        && let Some(weapons) = playing.weapons.as_ref()
                        && let Some(machine) = weapons.left_machine()
                        && let Some(weapon) = playing
                            .weapons
                            .as_ref()
                            .and_then(PlayerWeapons::left_weapon)
                        && let Some(data) = playing.weapon_cache.get(vfs, weapon)
                    {
                        let timing = data.timing;
                        vm.set_state(
                            machine.state(),
                            machine.spin_ratio(&timing),
                            playing.animation_time as f32,
                        );
                        vm.set_charge(machine.charge_clock(&timing));
                        if let Some((kind, _)) = weapon_ammo(weapon) {
                            vm.set_rounds(
                                weapons.ammo().count(kind),
                                playing.animation_time as f32,
                            );
                        }
                    }
                    // Both hands hold a weapon: each takes its two-weapon placement.
                    let two = playing.viewmodel.is_some() && playing.left_viewmodel.is_some();
                    if let Some(vm) = playing.viewmodel.as_mut() {
                        vm.set_hands(two, None);
                    }
                    if let Some(vm) = playing.left_viewmodel.as_mut() {
                        vm.set_hands(two, playing.viewmodel.as_ref().map(WeaponViewModel::fov));
                    }
                    // The sniper draws no weapon model while zoomed (`weapon-view.md` section 6).
                    // A ride hides it the same way (T09-162).
                    let zoomed = playing
                        .sniper_zoom
                        .as_ref()
                        .is_some_and(SniperZoom::is_zoomed)
                        || playing.session.weapons_put_down()
                        || playing.session.hands_busy()
                        // T10-020b: nor does a dead player.
                        || !playing.session.vitals().is_alive()
                        // T09-222: behind the player his body holds the weapons.
                        || playing.session.renders_in_third_person();
                    let mut vm = viewmodel::pose_hands(
                        playing.viewmodel.as_ref().filter(|_| !zoomed),
                        playing.left_viewmodel.as_ref().filter(|_| !zoomed),
                        playing.animation_time as f32,
                        &view,
                    );
                    // T04-164: the player's power-ups show on them.
                    if let (Some(vm), Some(looks)) = (&mut vm, playing.puppet_cache.power_ups()) {
                        let active = crate::power_up_look::active(&playing.session);
                        looks.dress_draws(&looks.worn(&active), &mut vm.draws);
                    }
                    if let Err(e) = renderer.set_viewmodel(vm) {
                        tracing::warn!(error = %e, "viewmodel weapon not drawn");
                    }
                    frame_stats::step(&mut self.stats, "weapon in view", &mut step);
                    // T04-050: the muzzle's flash and effects, with the weapon as it is posed; nothing of them
                    // while no weapon is drawn.
                    let time = playing.animation_time as f32;
                    let posed = playing
                        .viewmodel
                        .as_ref()
                        .filter(|_| !zoomed)
                        .map(|model| Posed { model, view });
                    // T04-051: what the casings are thrown into; not in a cutscene's shot.
                    let aspect = self.window.as_ref().map_or(4.0 / 3.0, |w| {
                        let (w, h) = w.size();
                        w as f32 / (h.max(1) as f32)
                    });
                    let sight = playing
                        .viewmodel
                        .as_ref()
                        .or(playing.left_viewmodel.as_ref())
                        .filter(|_| playing.session.gameplay().current_camera().is_none())
                        .and_then(|vm| ss2_render::widen_fov_x(vm.fov(), aspect))
                        .map(|pass_fov_x| Sight {
                            camera: options::with_fov(
                                playing.session.rendered_camera(aspect),
                                aspect,
                                self.game.video.fov,
                            ),
                            aspect,
                            pass_fov_x,
                        });
                    match &posed {
                        Some(posed) => playing.muzzle.update(posed, time, sight),
                        None => playing.muzzle.clear(),
                    }
                    let left_posed = playing
                        .left_viewmodel
                        .as_ref()
                        .filter(|_| !zoomed)
                        .map(|model| Posed { model, view });
                    match &left_posed {
                        Some(posed) => playing.left_muzzle.update(posed, time, sight),
                        None => playing.left_muzzle.clear(),
                    }
                    // The pass takes one set of particles: both muzzles go into it.
                    let mut flashes = Default::default();
                    playing.left_muzzle.append(
                        renderer,
                        self.levels.vfs(),
                        left_posed.as_ref().map(|p| p as &dyn ViewModelSlots),
                        time,
                        &mut flashes,
                    );
                    playing.muzzle.append(
                        renderer,
                        self.levels.vfs(),
                        posed.as_ref().map(|p| p as &dyn ViewModelSlots),
                        time,
                        &mut flashes,
                    );
                    playing.muzzle.send(renderer, &flashes);
                }
                frame_stats::step(&mut self.stats, "muzzle flashes", &mut step);
                draw_hud(
                    &mut self.draw_list,
                    &playing.name,
                    playing.session.mode() == Mode::Fly,
                );
                // T10-048: the game's own text over the world is the HUD's, in the game's fonts.
                let hand = InHand::of(self.touch_prefs.enabled, self.pad_in_use);
                let keys = self.controls.keys();
                let fire_key = keys.prompt_name(controls::FIRE, hand, "Mouse Button 1");
                let over = playing.session.game_over() || playing.team_out;
                self.hud.set_game_over(over, hand);
                self.hud.set_announcements(
                    playing.session.waiting_to_respawn(),
                    playing.the_end > 0.0,
                    &fire_key,
                );
                self.hud
                    .set_power_ups(hud_view::power_ups(&playing.session.active_power_ups()));
                // The debug lines, freshly drawn from the session's own state every frame.
                playing.debug_draw.clear();
                self.dev.apply_debug(&mut playing.debug_draw);
                draw_shot_marks(
                    &mut playing.debug_draw,
                    playing.session.projectiles(),
                    playing.session.impact_marks(),
                    self.debug_shots,
                );
                // T09-040: a debug box per spawned puppet still alive whose model
                // `puppet_render::rebuild` could not resolve or load; the rest draw their own
                // model instead (appended to the renderer's skinned pool above).
                debug_viz::draw_puppets(
                    &mut playing.debug_draw,
                    playing
                        .session
                        .gameplay()
                        .alive_puppets()
                        .map(|p| (p.position, p.hull, playing.puppet_draws.has_model(p.entity))),
                    DebugColor::GREEN,
                );
                // T09-016/T09-061: a debug box per still-in-the-world item whose model
                // `item_render::rebuild` could not resolve or load; the rest draw their own model
                // instead (appended to the renderer's skinned pool above).
                debug_viz::draw_items(
                    &mut playing.debug_draw,
                    playing
                        .session
                        .gameplay()
                        .alive_items()
                        .map(|i| (i.position, playing.item_draws.has_model(i.entity))),
                    DebugColor::YELLOW,
                );
                // T07-055: a debug box per spawned door whose model `door_render::rebuild` could
                // not resolve or load; the rest draw their own model instead (appended to the
                // renderer's skinned/world pools above). Such a door also never collides
                // (`GameplayWorld::set_door_model_resolved`).
                debug_viz::draw_doors(
                    &mut playing.debug_draw,
                    playing.session.gameplay().doors().filter_map(|(id, _)| {
                        let position = playing.session.gameplay().door_placement(id)?.position;
                        Some((position, playing.door_draws.has_model(id)))
                    }),
                    DebugColor::BLUE,
                );
                if developer {
                    crate::dev_layers::draw(&mut playing.debug_draw, &playing.session);
                }
                // T09-008: the main view's own field of view (`docs/re/weapon-view.md` section
                // summary point 5) needs the window's aspect ratio, widened and clamped there.
                let aspect = self
                    .window
                    .as_ref()
                    .map(|w| {
                        let (w, h) = w.size();
                        w as f32 / (h.max(1) as f32)
                    })
                    .unwrap_or(4.0 / 3.0);
                let mut camera = options::with_fov(
                    playing.session.rendered_camera(aspect),
                    aspect,
                    self.game.video.fov,
                );
                // T09-107: while a cutscene camera plays its shot is the view, with the letterbox
                // and the fade over it; the HUD and the weapon in hand are not drawn.
                let window = self.window.as_ref().map_or((1280.0, 720.0), |w| {
                    let (w, h) = w.size();
                    (w as f32, h as f32)
                });
                let near = match camera.projection {
                    Projection::Perspective { near, .. } => near,
                    Projection::Orthographic { .. } => 0.1,
                };
                if let Some(shot) = playing.cutscene.frame(
                    playing.session.gameplay(),
                    playing.animation_time as f32,
                    window,
                    near,
                ) {
                    camera = shot.camera;
                    let shot = shot.soften_flash(self.game.accessibility.flash_strength());
                    if let Some(canvas) = crate::window_canvas(window.0 as u32, window.1 as u32) {
                        shot.draw_into(&canvas, &mut self.draw_list);
                    }
                    if let Some(renderer) = self.renderer.as_mut()
                        && let Err(e) = renderer.set_viewmodel(None)
                    {
                        tracing::warn!(error = %e, "viewmodel weapon not hidden");
                    }
                }
                // T11-005: the static geometry, set every frame so that it is back without cheats.
                let world_drawn = !developer || self.dev.world_drawn();
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.set_draw_static(world_drawn);
                }
                // T10-134: the layers that need the renderer, the sound system or the co-op run.
                if developer {
                    if let Some(renderer) = self.renderer.as_ref() {
                        let mut drawn = Vec::new();
                        renderer.vis_groups_drawn(&camera, &mut drawn);
                        let scene = playing.session.scene();
                        crate::dev_layers::draw_vis_boxes(&mut playing.debug_draw, scene, &drawn);
                    }
                    if let Some(audio) = self.sound.game_audio() {
                        let voices = audio.sounding();
                        crate::dev_layers::draw_voices(&mut playing.debug_draw, &voices);
                    }
                }
                // T10-134: who else is in the game is no secret, so `net` needs no cheats.
                let net = playing
                    .debug_draw
                    .overlays()
                    .is_enabled(ss2_render_api::DebugCategory::Net);
                if net && let Some(coop) = &self.coop {
                    let local = playing.session.local_player();
                    let peers: Vec<_> = other_seats(&playing.session)
                        .into_iter()
                        .filter_map(|slot| {
                            Some(crate::dev_layers::Peer {
                                name: playing.session.player_name(slot)?.to_owned(),
                                feet: playing.session.player_info(slot)?.feet,
                                link: coop.link_of(slot, local),
                            })
                        })
                        .collect();
                    crate::dev_layers::draw_peers(&mut playing.debug_draw, &peers);
                }
                debug_lines = playing.debug_draw.lines().to_vec();
                if developer || (net && self.coop.is_some()) {
                    let labels =
                        crate::dev_layers::labels(&playing.debug_draw, &camera, window.0, window.1);
                    self.dev.set_labels(labels);
                }
                // T04-013: the effect entities' particles, stepped by the play time since the last
                // frame (a paused game holds them still) and seen from the final camera.
                // T06-030: what the fight sounds like, from the same events the particles show.
                frame_stats::step(&mut self.stats, "HUD and debug lines", &mut step);
                if let Some(vfs) = self.levels.vfs() {
                    let broke = playing.particles.as_ref().map_or_else(Vec::new, |p| {
                        let flying = playing.session.projectiles();
                        p.projectile_breaks(&events, &|id| flying.burst_velocity(id))
                    });
                    self.sound
                        .projectiles_broke(&mut playing.sounds, vfs, &broke);
                    events.extend(broke.into_iter().map(ss2_game::combat_fx::CombatFx::Broke));
                    let live: Vec<_> = playing.session.projectiles().views().collect();
                    self.sound.fight(&mut playing.sounds, vfs, &events, &live);
                    // T09-908: a thrown piece whose model has a `Flying` sound sounds while it is in the air.
                    self.sound
                        .pieces(&mut playing.sounds, vfs, playing.debris.pieces());
                    let (draws, cache) = (&playing.puppet_draws, &playing.puppet_cache);
                    let at = playing.animation_time as f32;
                    let poses = |death: &ss2_game::combat_fx::DeathBurst, names: &[String]| {
                        puppet_render::bone_poses(
                            draws,
                            cache,
                            death.entity,
                            &death.params_path,
                            names,
                            at,
                        )
                    };
                    let gameplay = playing.session.gameplay();
                    let speeds = |death: &ss2_game::combat_fx::DeathBurst| {
                        gameplay.death_velocity(death.entity)
                    };
                    playing.debris.take(&events, vfs, &poses, &speeds);
                    // T09-201: a breaking model's camera shake.
                    for (place, params) in playing.debris.shakes(&events, vfs) {
                        playing.session.gameplay_mut().shake_from(place, params);
                    }
                    playing.tracers.take(&events, playing.animation_time as f32);
                }
                frame_stats::step(&mut self.stats, "fight sounds and debris", &mut step);
                if let Some(particles) = playing.particles.as_mut() {
                    profiling::profile_scope!("particles");
                    let stepping = Instant::now();
                    let dt = (playing.animation_time - playing.particles_clock) as f32;
                    playing.particles_clock = playing.animation_time;
                    // T04-054: explosions, trails, impacts, death bursts and flames.
                    if let Some(vfs) = self.levels.vfs() {
                        let (draws, cache) = (&playing.puppet_draws, &playing.puppet_cache);
                        let time = playing.animation_time as f32;
                        let bones = |p: &ss2_game::combat_fx::BurningPuppet| {
                            puppet_render::bone_positions(draws, cache, p.entity, time)
                        };
                        let fight = crate::combat_particles::Fight {
                            events,
                            projectiles: playing.session.projectiles().views().collect(),
                            burning: playing.session.burning_puppets(),
                            bones: &bones,
                        };
                        particles.fight(fight, vfs);
                        // T09-318: the breath of a player who freezes.
                        let session = &playing.session;
                        let cold = if session.vitals().is_alive() {
                            session.freezing_ratio()
                        } else {
                            0.0
                        };
                        let shiver = particles.cold_breath(cold, &session.camera(), dt, vfs);
                        if let Some(volume) = shiver {
                            self.sound.shiver(&mut playing.sounds, volume);
                        }
                        particles.debris_trails(playing.debris.pieces(), vfs);
                        // T09-014: the flash and smoke at a shooting enemy's barrel.
                        let gameplay = playing.session.gameplay();
                        let playing_now = puppet_render::playing(draws, cache, gameplay, time);
                        // T09-905: and what the static models' clips start.
                        let statics = particles.static_clips(gameplay);
                        let static_ids: BTreeSet<_> = statics.iter().map(|p| p.id).collect();
                        let script_draw = &playing.script_draw;
                        let models = &playing.session.scene().skinned_models;
                        let place = |id, at: &crate::puppet_effects::SlotAt| {
                            if static_ids.contains(&id) {
                                return script_draw.slot_matrix(models, gameplay, id, at, time);
                            }
                            let slot = at.attachment.as_deref();
                            puppet_render::slot_matrix(draws, cache, id, slot, time)
                                .map(|on| on * at.local)
                        };
                        let clips = |id| {
                            if static_ids.contains(&id) {
                                script_anim::running(gameplay, id, STATIC_MODEL_FADE).collect()
                            } else {
                                puppet_render::running(draws, cache, gameplay, id, time)
                            }
                        };
                        let shakes = particles.follow_puppets(
                            playing_now.chain(statics),
                            &place,
                            &clips,
                            camera.position,
                            vfs,
                        );
                        // T09-500: the shakes the animations start (a heavy enemy's steps).
                        for (place, params) in shakes {
                            playing.session.gameplay_mut().shake_from(place, params);
                        }
                        // T04-164: the sparks of the players' power-ups.
                        if let Some(looks) = cache.power_ups() {
                            let me = playing.session.local_player();
                            let bodies = std::iter::once((me, &playing.player_body))
                                .chain(playing.seat_bodies.iter().map(|(s, b)| (*s, b)));
                            let sparks = crate::power_up_look::sparks(looks, bodies);
                            particles.follow_power_ups(&sparks, vfs);
                        }
                    }
                    particles.set_density(self.quality.particle_density);
                    particles.sync(playing.session.gameplay_mut());
                    // T04-055: the particles that bounce do so on the level's static geometry.
                    particles.step(dt, camera.position, Some(playing.session.collision_world()));
                    // T09-223: the flashes of the weapons in Sam's hands while the view is behind him.
                    let mut glow = bodies.glow;
                    if let (Some(renderer), Some(vfs)) = (self.renderer.as_mut(), self.levels.vfs())
                    {
                        glow.extend(playing.player_body.flash_glow(
                            renderer,
                            vfs,
                            &mut playing.puppet_cache,
                            playing.animation_time as f32,
                        ));
                    }
                    // T08-048: the flashes of the other players' weapons.
                    if let (Some(renderer), Some(vfs)) = (self.renderer.as_mut(), self.levels.vfs())
                    {
                        for body in playing.seat_bodies.values_mut() {
                            glow.extend(body.flash_glow(
                                renderer,
                                vfs,
                                &mut playing.puppet_cache,
                                playing.animation_time as f32,
                            ));
                        }
                    }
                    // T09-730: the beams of the beam guns in the players' hands.
                    if let (Some(renderer), Some(vfs)) = (self.renderer.as_mut(), self.levels.vfs())
                    {
                        let (session, cache) = (&playing.session, &mut playing.puppet_cache);
                        let time = playing.animation_time as f32;
                        let me = session.local_player();
                        let bodies = std::iter::once((me, &mut playing.player_body))
                            .chain(playing.seat_bodies.iter_mut().map(|(s, b)| (*s, b)));
                        for (seat, body) in bodies {
                            let Some(info) = session.player_info(seat) else {
                                continue;
                            };
                            let world = session.collision_world();
                            glow.extend(body.beam_glow(renderer, vfs, cache, world, &info, time));
                        }
                    }
                    // T09-014: the tracers, in the same blended pass.
                    if let (Some(renderer), Some(vfs)) = (self.renderer.as_mut(), self.levels.vfs())
                    {
                        let time = playing.animation_time as f32;
                        glow.extend(playing.tracers.runs(renderer, vfs, time));
                    }
                    particles.set_bodies(glow);
                    // T05-100, T05-101: the blob shadows under the puppets, the weapon pickups and the props, with the quality setting's switch.
                    let shadows = match self.renderer.as_mut() {
                        Some(renderer) if self.quality.shadows != ShadowQuality::Off => {
                            let mut casters = playing
                                .puppet_draws
                                .shadow_casters(&playing.puppet_cache, playing.session.gameplay());
                            casters.extend(item_render::shadow_casters(
                                playing.session.gameplay(),
                                &playing.item_cache,
                            ));
                            casters.extend_from_slice(&playing.static_casters);
                            // The players whose bodies are seen: Sam behind the view, the others in co-op.
                            let bodies: Vec<_> = std::iter::once(&playing.player_body)
                                .chain(playing.seat_bodies.values())
                                .map(|b| b.shadow(&playing.puppet_cache))
                                .collect();
                            casters.extend(bodies.iter().enumerate().filter_map(|(i, b)| {
                                let (bounds, transform, _) = b.as_ref()?;
                                Some(crate::blob_shadow::Caster {
                                    transform: *transform,
                                    bounds: *bounds,
                                    character: Some(crate::blob_shadow::Character::Player(i)),
                                })
                            }));
                            let world = playing.session.collision_world();
                            let ground = crate::blob_shadow::ground_in(world);
                            // T04-011: above the low setting the puppets' shadows have their shape.
                            let (draws, cache) = (&playing.puppet_draws, &playing.puppet_cache);
                            let time = playing.animation_time as f32;
                            let pose = |who| match who {
                                crate::blob_shadow::Character::Puppet(id) => {
                                    draws.pose_of(cache, id, time)
                                }
                                crate::blob_shadow::Character::Player(i) => {
                                    bodies.get(i)?.as_ref().map(|(_, _, pose)| pose.clone())
                                }
                            };
                            let outlines =
                                crate::outline_shadow::style(self.quality.shadows).map(|style| {
                                    crate::blob_shadow::Outlines {
                                        style,
                                        world,
                                        pose: &pose,
                                    }
                                });
                            playing.blob_shadows.runs(
                                renderer,
                                &casters,
                                (&ground, playing.session.gameplay().scenery_revision()),
                                &camera,
                                aspect,
                                outlines.as_ref(),
                            )
                        }
                        _ => Vec::new(),
                    };
                    particles.set_shadows(shadows);
                    if let Some(renderer) = self.renderer.as_mut() {
                        particles.draw(
                            renderer,
                            self.levels.vfs(),
                            &camera,
                            &playing.item_draws.groups,
                        );
                    }
                    frame_stats::lap(&mut self.stats, Stage::Particles, stepping);
                }
                frame_stats::step(&mut self.stats, "particles and shadows", &mut step);
                fog = playing.session.scene().fog_at(camera.position);
                blooms = playing.session.scene().blooms_at(camera.position);
                world = Some(camera);
                SKY
            }
            (Scene::Playing, None) => {
                self.draw_list.clear();
                theme::BACKGROUND
            }
        };
        if let Some(renderer) = self.renderer.as_mut()
            && let Err(e) = renderer.set_fog(fog)
        {
            tracing::warn!(error = %e, "fog refused");
        }
        // The graphics settings' bloom switch is the original's "Bloom" video option: off, no bloom volume is drawn.
        if !self.quality.bloom {
            blooms.clear();
        }
        if let Some(renderer) = self.renderer.as_mut()
            && let Err(e) = renderer.set_blooms(&blooms)
        {
            tracing::warn!(error = %e, "blooms refused");
        }
        // T09-039: called every frame, even with an empty slice outside `Playing`, so leaving the
        // level also clears whatever the renderer last drew (`docs/DEBUG_DRAW.md`).
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_debug_lines(&debug_lines);
        }
        // T10-003: the HUD over the world while a level plays (hidden during a cutscene: `hud_state_of`);
        // nothing is built in any other scene, so the menu and the loading screen are as they were.
        let window_px = self.window.as_ref().map_or((1280, 720), |w| w.size());
        // T03-008: a phone's notch and rounded corners are no place for the HUD.
        let insets = self
            .window
            .as_ref()
            .map_or_else(SafeInsets::default, PlatformWindow::safe_insets);
        self.hud.set_insets(ss2_ui::hud::Insets {
            left: insets.left,
            top: insets.top,
            right: insets.right,
            bottom: insets.bottom,
        });
        let mut step = Instant::now();
        if let (Scene::Playing, Some(Phase::Playing(playing))) = (self.state.scene, &self.phase)
            && world.is_some()
        {
            let vfs = self.levels.vfs();
            self.hud
                .build(self.renderer.as_mut(), vfs, window_px, &playing.hud_state);
        } else {
            self.hud.build(None, None, window_px, &HudState::default());
        }
        frame_stats::step(&mut self.stats, "HUD", &mut step);
        // T03-009: the touch controls over the picture, in a level in play.
        self.draw_touch_controls(window_px, insets);
        // T03-105: or, over the options, the screen on which they are arranged.
        let arranging = self.draw_touch_editor(window_px, insets);
        // T07-096: a file of the player's that could not be written, said once, over whatever is on the screen.
        if let Some(text) = crate::write_trouble::take_notice() {
            self.tell(text);
        }
        if let Some((text, until)) = &self.notice {
            if Instant::now() < *until {
                crate::write_trouble::draw_notice(&mut self.draw_list, text);
            } else {
                self.notice = None;
            }
        }
        self.draw_update_line();
        // T08-043: what a co-op client waits for (the connection, the first snapshot) or lost.
        if let Some((text, cover)) = self.coop_banner()
            && self.state.scene == Scene::Playing
        {
            let text = ss2_ui::own_text::say(self.hud.strings(), &text);
            crate::coop_app::draw_banner(&mut self.draw_list, &text, cover);
        }
        // T08-025e: how far a recording is, and the keys to watch it with.
        if self.is_playing()
            && let Some(text) = self.coop.as_ref().and_then(|c| c.watch_line())
        {
            let text = ss2_ui::own_text::say(self.hud.strings(), &text);
            crate::coop_watch::draw(&mut self.draw_list, &text);
        }
        // T08-145: the way out of the wait, for a finger as for a key.
        if self.coop_wait && self.state.scene == Scene::Playing {
            let strings = self.hud.strings();
            let label = ss2_ui::own_text::say(strings, "Cancel");
            let hint = ss2_ui::own_text::say(strings, "Esc or Back also cancels");
            crate::coop_app::draw_cancel(&mut self.draw_list, &label, &hint);
        }
        // T10-196: none of the co-op overlays (the deaths, the name tags, the pings, the chat, "Watching", the score table) is
        // drawn over the statistics screen that ends the level, with or without the menu's skin.
        let in_play = self.shows_co_op_overlays();
        // T09-775: the team's deaths.
        if in_play
            && let Some(Phase::Playing(playing)) = &self.phase
            && let Some(metrics) = crate::window_metrics(window_px.0, window_px.1)
        {
            // T08-120: not under the score table, which says who is dead and is drawn over them.
            if self.scoreboard.is_empty() {
                // T10-196: where the system leaves the screen clear (a phone's cut-out), clear of the power-up column.
                playing.team_notes.draw(
                    &mut self.draw_list,
                    metrics.clear_area(),
                    self.chat.clear_below(),
                );
            }
            self.draw_team_marks(metrics.visible_area());
            self.chat.draw(&mut self.draw_list);
        }
        // T08-061 begin: the watched teammate's name and the switch keys.
        if in_play
            && let Some(lines) = &self.spectating
            && let Some(metrics) = crate::window_metrics(window_px.0, window_px.1)
        {
            let strings = self.hud.strings();
            let lines = lines
                .clone()
                .map(|l| ss2_ui::own_text::say(strings, &l).into_owned());
            crate::spectate_hud::draw(&mut self.draw_list, metrics.visible_area(), &lines);
        }
        // T08-061 end.
        // T08-048: the co-op scoreboard.
        if in_play
            && !self.scoreboard.is_empty()
            && let Some(metrics) = crate::window_metrics(window_px.0, window_px.1)
        {
            crate::scoreboard::draw(
                &mut self.draw_list,
                metrics.visible_area(),
                &self.scoreboard,
                self.hud.strings(),
            );
        }
        let rendering = Instant::now();
        // T04-019b: with `r_gpu_times` on, the passes are timed on the GPU and the overlay shows the last result.
        if let Some(renderer) = self.renderer.as_mut() {
            let on = self.dev.gpu_times_on();
            // `SS2_FRAME_STATS=1` logs the pass times with each report.
            let logged = self.stats.as_ref().is_some_and(FrameStats::reports);
            // T04-151: the render scale follows the GPU's time, so a game that has it on times its passes.
            let supported =
                renderer.set_gpu_timing(on || logged || self.quality.dynamic_resolution);
            let times = renderer.gpu_pass_times();
            self.dev.set_gpu_lines(match (on, supported, times) {
                (false, ..) => Vec::new(),
                (true, true, None) => vec!["gpu: waiting for the first frame".to_owned()],
                (true, _, times) => ss2_render_api::frame_timing::gpu_lines(times),
            });
        }
        // T10-007b: the console and the frame-rate overlay, over whatever is drawn.
        let dev_overlay = self.with_keyboard(self.dev.overlay());
        // T03-046: the first pictures of a level are drawn for the driver, and the player still sees the loading
        // screen, or black when a movie came in between.
        let cover = (world.is_some() && self.covered > 0).then(|| {
            self.covered -= 1;
            if self.loading_screen.is_up() {
                self.loading_screen.frame().clone()
            } else {
                let mut black = ss2_render::UiFrame::new();
                black.quad(ss2_ui::geometry::COVER, Color([0.0, 0.0, 0.0, 1.0]));
                black
            }
        });
        // T10-010b: the placeholder screens; the skinned ones and the HUD take the option where they are built.
        if self.game.accessibility.high_contrast && world.is_none() && !skinned {
            ss2_ui::high_contrast::list(&mut self.draw_list);
        }
        let (rendered, picture) = {
            profiling::profile_scope!("render");
            if let Some(renderer) = self
                .renderer
                .as_mut()
                .filter(|_| !loading_shown && cover.is_none())
            {
                self.loading_screen.leave(renderer);
                if self.coop_screen.is_none() {
                    self.coop_ux.page.set(renderer, &self.levels, None);
                }
            }
            let screen = match () {
                () if movie_shown => self.movie.as_ref().map(|movie| movie.frame()),
                () if loading_shown => Some(self.loading_screen.frame()),
                () if arranging => Some(self.hud.frame()),
                () if skinned => Some(self.menu_view.frame()),
                () => None,
            };
            let picture = dev_console::picture(
                world.is_some(),
                self.hud.frame(),
                screen,
                &self.draw_list,
                dev_overlay.as_ref(),
            );
            let rendered = self
                .renderer
                .as_mut()
                .map(|renderer| match (&world, &picture) {
                    (Some(camera), _) if cover.is_some() => renderer.render_world_with_frame(
                        camera,
                        &DrawList::default(),
                        cover.as_ref().unwrap_or(self.loading_screen.frame()),
                        clear,
                    ),
                    (Some(camera), Picture::WorldFrame(frame)) => {
                        renderer.render_world_with_frame(camera, &self.draw_list, frame, clear)
                    }
                    (Some(camera), _) => renderer.render_world(camera, &self.draw_list, clear),
                    (None, Picture::Frame(frame)) => renderer.render_frame(frame, clear),
                    (None, _) => renderer.render(&self.draw_list, clear),
                });
            (rendered, picture)
        };
        // T03-046: and the driver is done with all it was given before the player sees the level. It goes on for a
        // tenth of a second after the first pictures, and the frame it then catches up with waits for it.
        if cover.is_some()
            && self.covered == 0
            && let Some(renderer) = &self.renderer
        {
            renderer.finish_gpu_work();
        }
        frame_stats::lap(&mut self.stats, Stage::Render, rendering);
        if let (Some(stats), Some(renderer)) = (&mut self.stats, &self.renderer) {
            stats.record_wait(renderer.picture_wait());
        }
        if let Some(Err(e)) = rendered {
            // T03-101: what the graphics card cannot do any more ends the program, with the game saved and a plain word.
            self.stop_for_graphics(&format!("rendering failed: {e}"));
            return;
        }
        if self.capture_pending && self.canvas().is_some() {
            self.capture_pending = false;
            if let (Some(renderer), Some(dir)) = (&mut self.renderer, &self.screenshot_dir) {
                // The picture that was just shown, the console and the overlays with it.
                let image = match (&world, &picture) {
                    (Some(camera), Picture::WorldFrame(frame)) => renderer
                        .render_world_with_frame_to_image(camera, &self.draw_list, frame, clear),
                    (Some(camera), _) => {
                        renderer.render_world_to_image(camera, Some(&self.draw_list), clear)
                    }
                    (None, Picture::Frame(frame)) => renderer.render_frame_to_image(frame, clear),
                    (None, _) => renderer.capture_frame(Some(&self.draw_list), clear),
                };
                // T03-098: the picture is encoded and written by a thread; the frame only reads it back.
                match image {
                    Ok(image) => {
                        screenshot::save_interactive_later(dir.clone(), image);
                    }
                    Err(error) => tracing::warn!(%error, "cannot save screenshot"),
                }
            }
        }
    }
}

/// Whether this lifecycle event holds the game (opens the pause menu): the app going to the background always does; a
/// lost focus does on a phone, where it means the notification shade, a call or a split-screen app took the screen,
/// and not on a PC, where the game goes on in a window behind another (as it always has).
fn pauses_the_game(event: &LifecycleEvent, phone: bool) -> bool {
    match event {
        LifecycleEvent::Suspended => true,
        LifecycleEvent::FocusChanged(false) => phone,
        _ => false,
    }
}

/// How far the stick must be pushed to count as held (the navigator's own dead zone).
const STICK_NEUTRAL: f32 = 0.5;

/// The longest step, in seconds, by which a level in play advances in one frame (T03-101).
const MAX_WORLD_STEP: f32 = 0.1;

impl AppHandler for App {
    fn event(&mut self, event: PlatformEvent) -> AppControl {
        if matches!(event, PlatformEvent::Input(_)) {
            self.screen_rest.touched();
        }
        // T03-106: the menus are laid out for the finger the display needs, before anything is pressed on them.
        self.sync_finger();
        // T10-213: a press and the text that comes with it tell what is printed on the key, whoever takes them.
        match &event {
            PlatformEvent::Input(InputEvent::Text(text)) => ss2_ui::key_words::typed(text),
            PlatformEvent::Input(InputEvent::Key {
                key, pressed: true, ..
            }) => ss2_ui::key_words::pressed(controls::name_of(Binding::Key(*key))),
            _ => ss2_ui::key_words::pressed(None),
        }
        // T10-037: a file or folder dropped on the window is the game's folder for the wizard; nothing else takes it.
        if let PlatformEvent::Input(InputEvent::FileDropped(path)) = &event {
            if let Some(wizard) = &mut self.wizard {
                wizard.handle(WizardInput::Dropped(path.clone()));
            }
            return self.control();
        }
        if let PlatformEvent::Input(input) = &event {
            self.wizard_keys.follow(input);
            self.follow_directions(input);
            if self.follow_device(input) {
                return self.control();
            }
        }
        // T10-007b: the developer console opens on the back quote and then takes the keyboard.
        if let PlatformEvent::Input(input) = &event {
            let text_field = self.wizard.is_some()
                || self.slots.as_ref().is_some_and(SlotScreen::naming)
                || self.profile_naming()
                || self.coop_typing()
                || self.menu.options_capturing();
            if let Some(opened) = self.dev.event(input, text_field) {
                if opened {
                    // What the game holds when the console opens is let go, so a key does not stay down behind it.
                    self.controls.release_all();
                    self.drop_held_scope();
                }
                return self.control();
            }
        }
        if self.start_event(&event) {
            return self.control();
        }
        // T03-105: the screen on which the touch controls are arranged takes everything.
        if self.touch_editor.is_some() && self.touch_editor_event(&event) {
            return self.control();
        }
        // T03-004: a finger is a mouse in the menus (and, with T03-009, the touch controls in a level).
        if let PlatformEvent::Input(InputEvent::Touch { id, phase, x, y }) = event {
            return self.touch_event(id, phase, x, y);
        }
        if self.keyboard_mouse(&event) || self.keyboard_pad(&event) {
            return self.control();
        }
        if self.mouse_as_finger(&event) {
            return self.control();
        }
        // T10-165: a demo takes the keys and the mouse.
        if self.demo.is_some() && self.demo_event(&event) {
            return self.control();
        }
        // A story movie takes the keys, the mouse and the pad: they skip it, and nothing else hears them.
        if self.movie.is_some() && self.movie_event(&event) {
            return self.control();
        }
        if let PlatformEvent::Input(InputEvent::Key {
            key,
            pressed,
            repeat,
        }) = &event
        {
            if !pressed {
                self.menu_keys.remove(key);
            } else if !repeat {
                if self.is_playing() {
                    self.menu_keys.remove(key);
                } else {
                    self.menu_keys.insert(*key);
                }
            } else if !self.is_playing() && !self.menu_keys.contains(key) {
                return self.control();
            }
        }
        // Yes, No and the F keys act once a press, as the original's menu commands do (`docs/re/gui.md`); only the
        // directions, and Backspace in a text field, go on while held. A held Esc must not pause a game again
        // as soon as it has resumed it either.
        if let PlatformEvent::Input(InputEvent::Key {
            key,
            pressed: true,
            repeat: true,
        }) = &event
            && acts_once(*key)
        {
            return self.control();
        }
        if let PlatformEvent::Input(input @ (InputEvent::Key { .. } | InputEvent::Text(_))) = &event
            && self.wizard.is_some()
        {
            self.wizard_input(input);
            return self.control();
        }
        if let PlatformEvent::Input(input @ (InputEvent::Key { .. } | InputEvent::Text(_))) = &event
            && self.slots.as_ref().is_some_and(SlotScreen::naming)
        {
            self.naming_input(input);
            return self.control();
        }
        if let PlatformEvent::Input(input @ (InputEvent::Key { .. } | InputEvent::Text(_))) = &event
            && self.coop_screen.is_some()
            && matches!(self.state.scene, Scene::Menu)
        {
            self.coop_key_input(input);
            return self.control();
        }
        if let PlatformEvent::Input(input @ (InputEvent::Key { .. } | InputEvent::Text(_))) = &event
            && self.profile_naming()
        {
            self.profile_naming_input(input);
            return self.control();
        }
        if self.menu_capture(&event) {
            return self.control();
        }
        // T08-048: Escape while a co-op client waits for the host's level leaves to the main menu.
        if self.coop_wait
            && let PlatformEvent::Input(input) = &event
            && wait_leave_pressed(input)
        {
            self.coop_leave = Some(LEFT_COOP.to_owned());
            return self.control();
        }
        // T10-014b: while the chat's line is open the keyboard types; the mouse still looks.
        if let PlatformEvent::Input(input @ (InputEvent::Key { .. } | InputEvent::Text(_))) = &event
            && self.is_playing()
            && self.chat.is_open()
            && self.coop.is_some()
        {
            self.chat.input(input);
            return self.control();
        }
        // T08-185: and its buttons and wheel do nothing in the game: a click while one writes is no shot. What the touch controls
        // feed in is a finger on a button and counts.
        if let PlatformEvent::Input(
            input @ (InputEvent::MouseButton { pressed: true, .. } | InputEvent::Scroll { .. }),
        ) = &event
            && self.is_playing()
            && self.chat.is_open()
            && self.coop.is_some()
            && !self.touch_synthetic
        {
            if matches!(input, InputEvent::MouseButton { .. }) {
                self.capture_cursor(true);
            }
            return self.control();
        }
        if let PlatformEvent::Input(input) = &event
            && self.is_playing()
        {
            self.play_input(input.clone());
            return self.control();
        }
        match event {
            PlatformEvent::Lifecycle(LifecycleEvent::CloseRequested) => {
                // T09-912: the window is closed (Alt+F4, the X, a logoff): where the player stood is kept as on a phone. The
                // write is waited for here; `exiting` waits for it too.
                self.save_where_left_off();
                crate::save_writer::flush();
                self.exit = true;
            }
            // T03-138: the phone is running short of memory: give back what can be done without.
            PlatformEvent::Lifecycle(LifecycleEvent::LowMemory) => self.low_memory(),
            PlatformEvent::Lifecycle(event @ LifecycleEvent::FocusChanged(focused)) => {
                self.os_focused = focused;
                self.apply_focus();
                if pauses_the_game(&event, cfg!(target_os = "android")) {
                    self.pause_if_playing();
                    // T03-139: a phone may close an app that is not in front without another word, and Android 8 stops one
                    // behind a dark screen without telling it at all (T03-135): what is played is kept here too.
                    self.save_where_left_off();
                } else if focused && self.is_playing() {
                    // T03-101: the platform let go of the mouse when the focus went (the system drops the grab with it): it is
                    // taken again as the focus comes back, and not only by the click that used to be the way (a click
                    // that fired a shot, and until it the cursor roamed over the desktop with the camera turning).
                    self.capture_cursor(true);
                }
            }
            // T03-008: the app went to the background (Android) or came back: the sound is off and the game held
            // meanwhile, as the pause menu holds it, and it stays held until the player resumes.
            PlatformEvent::Lifecycle(event @ LifecycleEvent::Suspended) => {
                self.in_background = true;
                self.apply_focus();
                if pauses_the_game(&event, cfg!(target_os = "android")) {
                    self.pause_if_playing();
                }
                self.save_where_left_off();
            }
            PlatformEvent::Lifecycle(LifecycleEvent::Resumed) => {
                self.in_background = false;
                self.apply_focus();
            }
            PlatformEvent::Lifecycle(
                LifecycleEvent::Resized { width, height }
                | LifecycleEvent::SurfaceReady(ss2_platform_api::SurfaceInfo {
                    width, height, ..
                }),
            ) => {
                // T03-101: a window of no area is a minimised one; the next size is its restoring.
                self.minimised = width == 0 || height == 0;
                if let Some(r) = self.renderer.as_mut() {
                    r.resize(width, height);
                }
            }
            PlatformEvent::Input(InputEvent::Key {
                key,
                pressed: true,
                repeat,
            }) => self.key_pressed(key, repeat),
            PlatformEvent::Input(InputEvent::Scroll { dy, .. }) => {
                if let Some(wizard) = &mut self.wizard {
                    wizard.wheel(dy);
                } else if let Some(profiles) = &mut self.profile_screen {
                    profiles.wheel(dy);
                } else if let Some(slots) = &mut self.slots {
                    slots.wheel(dy);
                } else if self.wizard.is_none()
                    && self.setup.is_none()
                    && matches!(self.state.scene, Scene::Playing)
                    && let Some(Phase::Picking(picker)) = &mut self.phase
                {
                    picker.wheel(dy);
                } else if matches!(self.state.scene, Scene::Menu) && self.wizard.is_none() {
                    // T10-005b: on the other menu screens the wheel moves the focus a row a notch (a list scrolls with it).
                    self.menu_wheel += dy;
                    while self.menu_wheel.abs() >= 1.0 {
                        let nav = if self.menu_wheel > 0.0 {
                            NavInput::Up
                        } else {
                            NavInput::Down
                        };
                        self.menu_wheel -= self.menu_wheel.signum();
                        self.dispatch(UiInput::Nav(nav));
                    }
                }
            }
            PlatformEvent::Input(InputEvent::CursorMoved { x, y }) => {
                self.cursor = Vec2 { x, y };
                self.pointer(UiInput::PointerMoved);
            }
            PlatformEvent::Input(InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed,
            }) => self.left_button(pressed),
            // T10-166: these come up by themselves out of play, where the right mouse button is the secondary fire and the
            // pad's B the crouch, and going back from them costs the player the level or the co-op game: Escape, Start and
            // the mouse's Back button leave them. The statistics' button bar has a place to click, and names B.
            PlatformEvent::Input(InputEvent::MouseButton {
                button: MouseButton::Right,
                pressed: true,
            }) if self.level_loads() || self.waits_for_host() => {}
            PlatformEvent::Input(InputEvent::GamepadButton {
                button: GamepadButton::East,
                pressed: true,
                ..
            }) if self.level_loads() => {}
            // The original's menus take the right button as Back; so do the statistics and the first start, or the mouse
            // alone would not get out of them (T10-166).
            PlatformEvent::Input(InputEvent::MouseButton {
                button: MouseButton::Right | MouseButton::Back,
                pressed: true,
            }) => self.dispatch(UiInput::Nav(NavInput::Back)),
            PlatformEvent::Input(InputEvent::GamepadButton {
                button, pressed, ..
            }) => match button {
                GamepadButton::DPadUp
                | GamepadButton::DPadDown
                | GamepadButton::DPadLeft
                | GamepadButton::DPadRight => self.step_dpad(),
                GamepadButton::West if pressed => self.side_button(Side::First),
                GamepadButton::North if pressed => self.side_button(Side::Second),
                _ => {
                    if pressed && let Some(nav) = nav_for_button(button) {
                        self.dispatch(UiInput::Nav(nav));
                    }
                }
            },
            _ => {}
        }
        self.control()
    }

    fn frame(&mut self, frame: &FrameInfo) -> AppControl {
        if self.stop_asked.load(std::sync::atomic::Ordering::Relaxed) {
            return self.event(LifecycleEvent::CloseRequested.into());
        }
        // T03-118: the desktop does not take the last picture (yet). A game others wait for goes on without; one's own stands
        // still, as the picture does, until the window is known to be hidden and is treated as a minimised one.
        if !self.minimised
            && self.coop.is_none()
            && self.dedicated.is_none()
            && self
                .renderer
                .as_ref()
                .is_some_and(Renderer::holds_a_picture)
        {
            return self.control();
        }
        profiling::frame();
        let started = Instant::now();
        // The frame that enters a level (spawning, the first upload) is not one of play.
        let was_playing = self.is_playing() && !self.entering() && self.covered == 0;
        // T03-098: what this thread reads from the archives from here on is a read in play.
        crate::frame_reads::arm(was_playing);
        ss2_render::made::take();
        // T10-123: the options' controller dead zone reaches the pad reader at once, in menus and in play.
        ss2_platform::gamepad::shared_stick_dead_zone().set(
            ss2_platform::gamepad::stick_dead_zone_of_slider(
                self.game.gameplay.controller_dead_zone,
            ),
        );
        self.poll_wizard();
        if self.wizard.is_none()
            && let Some(id) = self.start_level.take()
        {
            self.start_loading(&id);
        } else if self.wizard.is_none()
            && self.coop.is_none()
            && !self.coop_done
            && !self.coop_wait
            && self.phase.is_none()
            && self.state.scene == Scene::Menu
            && self.movie.is_none()
            && let Some(args) = crate::coop_app::requested()
            && matches!(args.role, crate::coop_runtime::CoopRole::Client { .. })
        {
            // T08-049: `--connect` without `--level`: connect first, the host names the level.
            self.begin_coop_wait(args);
        }
        self.start_boot_movies();
        // T03-101: a minimised window cannot be looked at: the level stands behind the pause menu until the player comes back
        // and goes on (in a co-op game the menu does not stop the others' world, as ever). Not while the level is still being
        // put on the GPU, which stands by itself. Asked every frame, not only as the window goes: a level that finishes
        // loading behind the task bar starts under the menu too.
        if self.minimised && !self.entering() {
            self.pause_if_playing();
        }
        let dt = frame.delta.as_secs_f32();
        self.clock += frame.delta;
        self.dev.record_frame(frame.delta);
        self.run_console_requests();
        self.cheats_tick();
        self.console_audio_tick();
        if let Some(loose) = self.levels.loose() {
            if let Some(Phase::Playing(playing)) = &mut self.phase {
                playing.session.forget_shot_files();
            }
            // Weapon numbers are not read again in a co-op game, where each side would get its own.
            let weapons = match (&mut self.phase, self.levels.vfs()) {
                (Some(Phase::Playing(playing)), Some(vfs)) if self.coop.is_none() => {
                    Some((&mut playing.weapon_cache, vfs))
                }
                _ => None,
            };
            let dt = frame.delta.as_secs_f32();
            self.hot_reload.tick(dt, loose, &self.sound, weapons);
        }
        if crate::app_hot_reload::enabled()
            && let Some(renderer) = &mut self.renderer
        {
            let dt = frame.delta.as_secs_f32();
            self.hot_reload.tick_shaders(dt, renderer);
        }
        self.rest_the_screen(frame.delta.as_secs_f32());
        self.touch_tick();
        self.keyboard_tick(frame.delta.as_secs_f32());
        // T04-052: a changed window mode or resolution the player has not kept is put back when its time is up.
        let commands = self.menu.tick(self.clock.as_secs_f32());
        if !commands.is_empty() {
            self.run_menu_commands(commands);
        }
        // T10-193: what waited for a slider to be let go, and what waited for a countdown to be answered.
        self.write_waiting_files(false);
        self.settle_options();
        self.profile_trip_return();
        // T04-020b: feed the dynamic-resolution controller and apply whatever render scale it (or the quality
        // setting, when dynamic resolution is off) decides on, before `self.redraw()` below draws this frame. T04-151: it is
        // fed the time the GPU took for the last pictures when the device gives it (`gpu_scale`), else this frame's real
        // wall-clock time (not a fixed-step or simulation time).
        if let Some(renderer) = &mut self.renderer {
            let scale = if self.quality.dynamic_resolution {
                let playing = self.state.scene == Scene::Playing;
                // Asked for here as well, so that the first frame to ask has times to wait for.
                let timed = renderer.set_gpu_timing(true);
                match self.scale_input.next(
                    timed.then(|| renderer.gpu_pass_times()),
                    renderer.gpu_frame_ms(),
                    dt * 1000.0,
                    playing,
                ) {
                    Some(ms) => self.dynres.frame(ms),
                    None => self.dynres.scale(),
                }
            } else {
                self.quality.render_scale
            };
            renderer.set_render_scale(scale);
            // T10-010b: the colour-blind player's correction of the whole picture.
            renderer.set_color_correction(ss2_ui::accessibility::correction(
                self.game.accessibility.colorblind,
            ));
            // T10-057: the UI size, for the layout and the drawing at once, and how far a wide HUD spreads.
            let ui = self.game.video.ui;
            // A slider in hand would run away from the pointer: the new size waits for its release.
            if !self.menu.options_dragging() {
                crate::set_ui_scale(ui.user_scale);
                renderer.set_ui_scale(ui.user_scale);
                self.hud.set_user_scale(ui.user_scale);
            }
            self.hud
                .set_narrow(ui.aspect == ss2_ui::scale::AspectMode::Letterbox);
            // T04-107: the display gamma ramp, the options screen's sliders over the install's own biases.
            renderer.set_gamma_ramp(crate::display_ramp::ramp(
                &self.install_ramp,
                &self.game.display,
            ));
        }
        self.step_held_directions();
        let menu = (self.menu_view.ready() && self.phase.is_none()
            || matches!(self.phase, Some(Phase::Picking(_))))
            && self.movie.is_none()
            // T10-165: a demo has no menu music over it.
            && self.demo.is_none();
        if self.menu_view.ready() {
            self.sound.load_menu_sounds(&[
                menu_view::MOVE_SOUND,
                menu_view::CHAT_SOUND,
                menu_view::SELECT_SOUND,
                menu_view::BACK_SOUND,
            ]);
            // The options screen's "Menu music" box: off leaves the menus silent.
            self.sound
                .menu_music(menu_view::MUSIC, menu && self.game.audio.menu_music);
        }
        let shared = self.coop.as_ref().is_some_and(|c| !c.is_recording())
            && self.level_end.is_none()
            && self.movie.is_none()
            && matches!(&self.phase, Some(Phase::Playing(p)) if p.entry.is_none());
        self.sound.sync(
            &self.state.settings,
            netricsa::world_sound_heard(
                self.is_playing(),
                self.netricsa_open(),
                self.console_holds_the_world(),
                shared,
            ),
            menu,
        );
        let ticking = Instant::now();
        {
            profiling::profile_scope!("logic");
            self.dedicated_tick(dt);
            self.advance_as_watched(dt);
            self.tell_of_a_slow_picture();
            self.step_updates();
        }
        frame_stats::lap(&mut self.stats, Stage::Logic, ticking);
        let drawing = Instant::now();
        if self.dedicated.is_none() {
            self.redraw();
        }
        self.end_stats_frame(was_playing, drawing.elapsed(), started.elapsed());
        if was_playing && self.window_focused {
            self.driver_watch.played(frame.delta.as_secs_f32());
        }
        // T10-130: the options' maximum frame rate; T09-854: and 20 for a window without the focus.
        let keeps_rate = self.hosting_coop()
            || self.dedicated.is_some()
            || self.frames_left.is_some()
            || self.stats.as_ref().is_some_and(FrameStats::reports);
        let limit = self.game.video.max_fps;
        let mut wait =
            frame_limit::in_force(limit, self.window_focused, keeps_rate, self.minimised);
        self.scale_input.limit = wait;
        let screen = ss2_platform::system_ui::system_ui();
        if self
            .screen_rate
            .holds(limit, self.state.settings.vsync, screen)
            && wait == limit
        {
            wait = 0;
        }
        self.frame_limiter.wait(wait);
        if let Some(renderer) = &mut self.renderer {
            self.screen_wait.wait(renderer.take_picture_wait());
        }
        if let Some(left) = self.frames_left.as_mut() {
            *left = left.saturating_sub(1);
            if *left == 0 {
                self.exit = true;
            }
        }
        self.control()
    }
}

impl PlatformApp for App {
    fn show_picture(&mut self) {
        if let (Some(renderer), Some(window)) = (self.renderer.as_mut(), &self.window)
            && renderer.holds_a_picture()
        {
            window.picture_follows();
            renderer.show_held_picture();
        }
    }

    fn window_ready(&mut self, window: &PlatformWindow) -> Result<(), String> {
        // Frames without a window are not the screen's; and it is asked for its rate again.
        self.screen_rate = ScreenRate::default();
        // T03-167: before the driver is asked for anything.
        self.driver_watch.set_in_use(true);
        // T03-008: back from the background (Android makes a new window) the renderer is still here, with its device,
        // images and world: it only needs a surface on the new window.
        if let Some(renderer) = self.renderer.as_mut()
            && !renderer.has_surface()
        {
            renderer
                .attach_surface(window.window().clone(), window.size())
                .map_err(|e| format!("cannot use the new window: {e}"))?;
        }
        if self.renderer.is_none() {
            let renderer = Renderer::new_windowed(
                window.display_handle(),
                window.window().clone(),
                window.size(),
                self.state.settings.vsync,
            )
            .map_err(|e| {
                self.driver_watch.gave_up();
                crate::failure::renderer_failure(&e)
            })?;
            let mut renderer = renderer;
            renderer.hold_pictures(window.is_told_when_to_show());
            let report = renderer.report();
            if let Some(note) =
                crate::failure::software_adapter_note(report.is_software(), &report.adapter)
            {
                tracing::warn!("{note}");
                self.slow_picture = true;
            }
            renderer.set_sky_fog(self.state.settings.sky_fog);
            // T04-020b: a player who has not chosen a quality starts from the tier the adapter suggests (software
            // or a weak device gets Low, an integrated GPU Medium, a discrete one High); a saved choice (T04-052) is kept.
            if !self.quality_chosen {
                self.quality = phone_default_quality(QualitySettings::preset(
                    renderer.report().default_quality_tier(),
                ));
                self.game.quality = self.quality.clone();
            }
            self.rebuild_dynamic_resolution();
            renderer.set_world_sampling(WorldSampling::from_quality(&self.quality, 16));
            renderer.set_view_distance(self.quality.view_distance);
            renderer.set_lod_bias(model_lod_bias(&self.quality, self.levels.vfs()));
            renderer.set_render_scale(if self.quality.dynamic_resolution {
                self.dynres.scale()
            } else {
                self.quality.render_scale
            });
            self.renderer = Some(renderer);
        }
        self.window = Some(window.clone());
        // T04-052: a saved window size is asked for once the window exists (the mode was part of creating it); without one the screen shows the size the
        // window opened with.
        let video = &mut self.game.video;
        if video.window_mode == WindowMode::Windowed {
            if !self.resolution_chosen {
                video.resolution = window.size();
            } else {
                // A size from a bigger screen would open a window whose edges are off this one.
                video.resolution = options::fit_saved_size(video.resolution, &window.monitors());
                if window.size() != video.resolution {
                    window.set_display(&video.display_request());
                }
            }
        }
        if self.is_playing() {
            self.capture_cursor(true);
        }
        Ok(())
    }

    fn exiting(&mut self) {
        self.driver_watch.set_in_use(false);
        // T03-175: a Mac's Command+Q ends the loop with no word of a closed window. (A phone saved as it lost the focus.)
        if !self.exit && cfg!(not(target_os = "android")) {
            self.save_where_left_off();
        }
        // T10-193: a slider that was let go with the game ending still gets its value kept.
        self.write_waiting_files(true);
        // T08-022b: a save on its way ends with the process otherwise.
        crate::save_writer::flush();
        self.say_goodbye();
    }

    fn window_lost(&mut self) {
        self.driver_watch.set_in_use(false);
        // T10-193: a phone that goes to the background may be ended there.
        self.write_waiting_files(true);
        // T03-008: the surface goes (it holds the window), the device and everything uploaded to it stay for the
        // window that comes next. A renderer that is dropped with the app takes its device with it.
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.release_surface();
        }
        self.window = None;
    }
}

/// Whether holding `key` down does no more than pressing it.
fn acts_once(key: KeyCode) -> bool {
    use KeyCode as K;
    matches!(
        key,
        K::Enter | K::NumpadEnter | K::Space | K::Escape | K::F1 | K::F2 | K::F3 | K::F4
    )
}

#[cfg(test)]
#[path = "app_tests.rs"]
pub(super) mod tests;

#[cfg(test)]
#[path = "app_flow_tests.rs"]
mod flow_tests;

#[cfg(test)]
#[path = "options_app_tests.rs"]
mod options_tests;

#[cfg(test)]
#[path = "options_census_tests.rs"]
mod options_census_tests;

#[cfg(test)]
#[path = "app_sound_tests.rs"]
mod sound_tests;

#[cfg(test)]
#[path = "preload_measure_tests.rs"]
mod preload_measure_tests;

#[cfg(test)]
#[path = "busy_moment_tests.rs"]
mod busy_moment_tests;

#[cfg(test)]
#[path = "evening_tests.rs"]
mod evening_tests;

#[cfg(test)]
#[path = "vram_tests.rs"]
mod vram_tests;

#[cfg(test)]
#[path = "app_music_tests.rs"]
mod music_tests;

#[cfg(test)]
#[path = "save_round_trip_tests.rs"]
mod save_round_trip_tests;

#[cfg(test)]
#[path = "campaign_tests.rs"]
mod campaign_tests;

#[cfg(test)]
#[path = "input_walk_tests.rs"]
mod input_walk_tests;

/// The render scale a phone starts at when the player has chosen no quality (T03-091): its GPU draws 2712 by 1220 pixels, and the
/// scale is the cheapest thing to give up (the UI is drawn at the screen's own resolution either way). Dynamic resolution may still
/// go lower. Any other platform keeps the tier's own scale.
pub(crate) const PHONE_RENDER_SCALE: f32 = 0.75;

/// The bias the models' levels are chosen by: the quality's own on top of the install's `ren_fLODBias`
/// ([`crate::level_session::install_lod_bias`]), as the particle amount of the install is kept under the quality's.
pub(crate) fn model_lod_bias(quality: &QualitySettings, vfs: Option<&dyn ss2_vfs::Vfs>) -> f32 {
    with_install_bias(
        quality.lod_bias,
        vfs.map_or(0.0, crate::level_session::install_lod_bias),
    )
}

/// A quality that saves on the models (a bias above 0) is not made finer by the install's value, which its owner may have
/// chosen for the original on a card that has little trouble with it.
fn with_install_bias(quality: f32, install: f32) -> f32 {
    if quality > 0.0 {
        quality + install.max(0.0)
    } else {
        quality + install
    }
}

/// `tier` as a player on a phone starts with it: the render scale no higher than [`PHONE_RENDER_SCALE`].
pub(crate) fn phone_default_quality(mut tier: QualitySettings) -> QualitySettings {
    if cfg!(target_os = "android") {
        tier.render_scale = tier.render_scale.min(PHONE_RENDER_SCALE);
    }
    tier
}

#[cfg(test)]
mod phone_quality_tests {
    use super::*;
    use ss2_render_api::quality::QualityTier;

    #[test]
    fn a_phone_caps_the_render_scale_and_every_other_platform_keeps_the_tier() {
        for tier in QualityTier::ALL {
            let preset = QualitySettings::preset(tier);
            let got = phone_default_quality(preset.clone());
            if cfg!(target_os = "android") {
                assert!(got.render_scale <= PHONE_RENDER_SCALE, "{tier:?}");
                assert_eq!(
                    got.render_scale,
                    preset.render_scale.min(PHONE_RENDER_SCALE)
                );
            } else {
                assert_eq!(got, preset, "{tier:?}");
            }
        }
    }
}
