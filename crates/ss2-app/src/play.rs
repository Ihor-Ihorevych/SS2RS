//! The play scene's parts that need no window (T03-037): where levels come from, loading one on a worker thread
//! with a progress bar, and the line of help drawn over the game.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use ss2_core::crew::{Crew, both, stop_if_given_up};
use ss2_game::difficulty::Difficulty;
use ss2_game::entities::GameplayError;
use ss2_game::play::{PlaySession, SpawnedLevel};
use ss2_physics::query::QueryWorld;
use ss2_render_api::scene_data::TextureData;
use ss2_ui::level_select::PickerEntry;
use ss2_ui::loading::{LoadingTracker, StageId};
use ss2_ui::{CANVAS_H, Color, DrawList, TextAlign, TextRun, Vec2};
use ss2_vfs::Vfs;
use ss2_world::collision::build_static;
use ss2_world::scene::{LevelScene, LoadProgress, LoadStage};

use crate::particles_view::LevelParticles;

use crate::level_session::{GameData, LoadedWorld};

/// The id of the procedural room that is always listed (useful without game data and for tests).
pub(crate) const TEST_ROOM_ID: &str = "test_room";

/// A loaded level, as [`Levels::load`] gives it.
pub(crate) struct LoadedLevel {
    /// The scene, its textures taken out ([`LevelScene::take_textures`]).
    pub(crate) scene: Arc<LevelScene>,
    /// The scene's textures, on the CPU only until they are on the GPU (T02-021).
    pub(crate) textures: Vec<TextureData>,
    /// The collision world.
    pub(crate) physics: QueryWorld,
    /// The raw `.wld` bytes (T09-001) for `PlaySession::spawn_gameplay_entities`; empty for the procedural test
    /// room, which has none.
    pub(crate) wld_bytes: Vec<u8>,
    /// What [`Loading`]'s thread made of the level beyond that (T07-091); `None` from [`Levels::load`].
    pub(crate) prepared: Option<Box<Prepared>>,
}

/// The parts of entering a level that need neither the window nor the GPU, done on the loading thread (T07-091):
/// done in the frame the level was entered, they held the window still for seconds.
pub(crate) struct Prepared {
    /// The level's session, its entities spawned and resolved ([`build_session`]).
    pub(crate) session: PlaySession,
    /// The level's particle effects as it starts.
    pub(crate) particles: Option<LevelParticles>,
}

/// The session of a level as it is loaded: the level's entities (those of `spawned`, or spawned here from
/// `wld_bytes`) and everything the game's files say about them.
pub(crate) fn build_session(
    scene: Arc<LevelScene>,
    physics: QueryWorld,
    wld_bytes: &[u8],
    spawned: Option<Result<SpawnedLevel, GameplayError>>,
    vfs: Option<&dyn Vfs>,
    level_id: &str,
    difficulty: Difficulty,
) -> PlaySession {
    let mut session = PlaySession::new(scene, physics);
    // T04-052: the difficulty the options screen (or the settings file) has; set before the level's spawners read it.
    session.set_difficulty(difficulty);
    // T09-001: the procedural test room has no `.wld` bytes, so there is nothing to spawn for it.
    if wld_bytes.is_empty() {
        return session;
    }
    let report = match spawned {
        Some(spawned) => spawned.map(|s| session.adopt_spawned_level(s)),
        None => session.spawn_gameplay_entities(wld_bytes),
    };
    match report {
        Ok(report) => tracing::info!(
            entities = report.entities.len(),
            unknown_classes = report.unknown.len(),
            unknown_records = report.unknown.values().sum::<usize>(),
            puppets = session.gameplay().puppet_count(),
            "gameplay entities spawned"
        ),
        Err(e) => tracing::warn!(error = %e, "gameplay entities not spawned"),
    }
    let Some(vfs) = vfs else {
        return session;
    };
    // T09-031b: the difficulty table of the game's (or a mod's) `GlobalGameParameters.rsc`, before the enemies are
    // given their health by it.
    session.load_difficulty_table(vfs);
    // T09-048: each puppet's own attacks from its `.ep` file.
    let counts = session.resolve_enemy_attacks(vfs);
    tracing::info!(
        resolved = counts.resolved,
        fallback = counts.fallback,
        behaviors = counts.behaviors,
        behaviors_missing = counts.behaviors_missing,
        orders = counts.orders,
        "enemy attacks resolved"
    );
    // T09-050: each puppet's own `GetKillScore`.
    let scored = session.resolve_kill_scores(vfs);
    tracing::info!(scored, "kill scores resolved");
    // T03-109: what a shot of each weapon needs, so that no first shot reads it.
    session.read_shot_files(vfs);
    // T09-222: the player's third-person camera.
    session.resolve_player_cameras(vfs);
    // T09-345: the level's spawner tweaks (`spawnertweaks.rsc`).
    let tweaked = session.load_spawner_tweaks(vfs, level_id);
    tracing::info!(tweaked, "spawner tweaks applied");
    // T09-070: the external `.mac` programs some macro entities run; the scripts boot on the session's first update.
    let macros = session.resolve_macro_files(vfs);
    tracing::info!(
        entities = macros.entities,
        programs = macros.programs_parsed,
        failed = macros.programs_failed + macros.files_failed,
        mac_files = macros.files_loaded,
        "level scripts loaded"
    );
    // T09-081: how long each sound entity's sound is, for `PlayOnceWait`.
    let lengths = crate::game_sound::resolve_sound_lengths(&mut session, vfs);
    tracing::info!(lengths, "sound entity lengths resolved");
    session
}

type LoadResult = Result<LoadedLevel, String>;

/// The levels the picker offers: the install's, if there is one, and the test room.
pub(crate) struct Levels {
    game: Option<GameData>,
    /// The texts of the language in force (T10-085), for the names a screen shows. The names that are stored (saves,
    /// records) stay the data's own.
    strings: std::sync::RwLock<ss2_ui::l10n::StringTable>,
}

impl Levels {
    /// Levels from `game` (none when there is no install) plus the test room.
    pub(crate) fn new(game: Option<GameData>) -> Self {
        Self {
            game,
            strings: std::sync::RwLock::default(),
        }
    }

    /// The language the shown names are written in (T10-085).
    pub(crate) fn set_strings(&self, strings: ss2_ui::l10n::StringTable) {
        if let Ok(mut held) = self.strings.write() {
            *held = strings;
        }
    }

    /// A `.nfo` `NAME` as a screen shows it: the table's text for its key, else its English one.
    pub(crate) fn said(&self, name: &str) -> String {
        let name = name.trim();
        let line = match self.strings.read() {
            Ok(strings) => crate::strings::script_line(&strings, name),
            Err(_) => name.to_owned(),
        };
        display_name(&line).to_owned()
    }

    /// [`Self::entries`] with the names in the player's language.
    pub(crate) fn shown_entries(&self) -> Vec<PickerEntry> {
        let mut entries = self.entries();
        for entry in &mut entries {
            if let Some(shown) = self.shown_name_if_known(&entry.id) {
                entry.label = shown;
            }
        }
        entries
    }

    /// The install's folder, when there is one.
    pub(crate) fn data_folder(&self) -> Option<&std::path::Path> {
        self.game.as_ref()?.root()
    }

    /// The level list of "Custom Level" (T10-164): as [`Self::shown_entries`], the install's levels in the order
    /// of their world files' paths, as the original sorts them, and like it without the levels whose `MAP_TYPE` names
    /// kinds but not `COOP` (the deathmatch ones). A mod's level for `SINGLE` alone, which the original leaves out
    /// too, is listed: it is made for this very screen.
    pub(crate) fn custom_entries(&self) -> Vec<PickerEntry> {
        let mut levels: Vec<_> = self.game.iter().flat_map(|g| g.levels()).collect();
        levels.sort_by(|a, b| a.wld.as_str().cmp(b.wld.as_str()));
        let at = |id: &str| levels.iter().position(|l| l.id == id);
        let mut entries = self.shown_entries();
        // The test room is no file of the install and stays last.
        entries.sort_by_key(|e| at(&e.id).unwrap_or(usize::MAX));
        entries.retain(|e| {
            at(&e.id).is_none_or(|i| {
                let level = levels[i];
                level.map_types.is_empty()
                    || ["COOP", "SINGLE"].iter().any(|k| level.has_map_type(k))
            })
        });
        entries
    }

    /// The name of the install's level `id` in the player's language; `None` for a level that is not the install's
    /// or has no name.
    pub(crate) fn shown_name_if_known(&self, id: &str) -> Option<String> {
        let tagged = self.tagged_name_of(id);
        (!tagged.trim().is_empty()).then(|| self.said(&tagged))
    }

    /// The name of `id` in the player's language.
    pub(crate) fn shown_name(&self, id: &str) -> String {
        self.shown_name_if_known(id)
            .unwrap_or_else(|| self.name_of(id))
    }

    /// What the picker lists: the install's levels by group, then the test room.
    pub(crate) fn entries(&self) -> Vec<PickerEntry> {
        let mut out: Vec<PickerEntry> = self
            .game
            .iter()
            .flat_map(|g| g.levels())
            .map(|l| PickerEntry::new(&l.id, &l.group, display_name(&l.name)))
            .collect();
        out.push(PickerEntry::new(TEST_ROOM_ID, "development", "Test room"));
        out
    }

    /// Load the level `id` with its collision world.
    ///
    /// # Errors
    /// An unknown id, a world file that cannot be read, or broken collision data.
    #[cfg(test)]
    pub(crate) fn load(&self, id: &str, progress: &mut dyn FnMut(LoadProgress)) -> LoadResult {
        self.load_spawning(id, false, progress)
            .map(|(level, _)| level)
    }

    /// [`Self::load`], with `spawn` also giving the level's gameplay entities, made while its scene is read.
    fn load_spawning(
        &self,
        id: &str,
        spawn: bool,
        progress: &mut dyn FnMut(LoadProgress),
    ) -> Result<(LoadedLevel, Option<Result<SpawnedLevel, GameplayError>>), String> {
        // T09-001: the level's own raw `.wld` bytes, the ones the scene was read from (T02-045),
        // so the caller can spawn the level's gameplay entities (`PlaySession::spawn_gameplay_entities`)
        // on top of it. The procedural test room has no `.wld` file, hence no bytes.
        let LoadedWorld {
            mut scene,
            wld_bytes,
            mut spawned,
        } = self.scene(id, spawn, progress)?;
        // T02-021: the texels leave the scene, to be dropped once they are on the GPU.
        let textures = scene.take_textures();
        let scene = Arc::new(scene);
        progress(LoadProgress {
            stage: LoadStage::Collision,
            done: 0,
            total: 1,
        });
        let (physics, ()) = both(
            || build_static(&scene),
            || {
                if let (Some(Ok(spawned)), Some(vfs)) = (&mut spawned, self.vfs()) {
                    spawned.read_ahead(vfs);
                }
            },
        );
        let physics = physics.map_err(|e| format!("collision of {id}: {e}"))?;
        progress(LoadProgress {
            stage: LoadStage::Collision,
            done: 1,
            total: 1,
        });
        let level = LoadedLevel {
            scene,
            textures,
            physics,
            wld_bytes,
            prepared: None,
        };
        Ok((level, spawned))
    }

    /// [`Self::load`] with the level's session and particle effects made too (T07-091): the entities are spawned on
    /// a second thread while the scene is read ([`GameData::load_world`]), the rest follows the scene on this one.
    fn load_to_play(
        &self,
        id: &str,
        difficulty: Difficulty,
        progress: &mut dyn FnMut(LoadProgress),
    ) -> LoadResult {
        let (mut level, spawned) = self.load_spawning(id, true, progress)?;
        stop_if_given_up();
        let physics = std::mem::replace(
            &mut level.physics,
            build_static(&LevelScene::test_room()).map_err(|e| e.to_string())?,
        );
        let vfs = self.vfs();
        let session = build_session(
            level.scene.clone(),
            physics,
            &level.wld_bytes,
            spawned,
            vfs,
            id,
            difficulty,
        );
        stop_if_given_up();
        let particles = vfs.map(|vfs| {
            let mut particles = LevelParticles::load(session.gameplay(), vfs);
            particles.load_fight(session.scene(), session.gameplay(), vfs);
            particles
        });
        stop_if_given_up();
        level.prepared = Some(Box::new(Prepared { session, particles }));
        Ok(level)
    }

    /// Another game in the level `id`, which was being played (T02-049): its scene, its collision world, its navigation
    /// mesh and the effect files it had read are those of the game before, and its session is made of the level's file
    /// by the same steps as [`Self::load_to_play`]'s, so that nothing of that game is in it.
    fn load_again(
        &self,
        id: &str,
        difficulty: Difficulty,
        played: Played,
        progress: &mut dyn FnMut(LoadProgress),
    ) -> LoadResult {
        let world_stage = |done| LoadProgress {
            stage: LoadStage::World,
            done,
            total: 1,
        };
        progress(world_stage(0));
        let Played { session, particles } = played;
        let ground = session
            .into_ground()
            .map_err(|e| format!("collision of {id}: {e}"))?;
        let vfs = self.vfs();
        let (wld_bytes, spawned) = if id == TEST_ROOM_ID {
            (Vec::new(), None)
        } else {
            let game = self.game.as_ref().ok_or("there is no game data")?;
            let level = game
                .find(id)
                .ok_or_else(|| format!("no level named '{id}'"))?;
            let (bytes, spawned) = game.spawn_again(level, ground.nav)?;
            (bytes, Some(Ok(spawned)))
        };
        stop_if_given_up();
        progress(world_stage(1));
        let scene = ground.scene;
        let session = build_session(
            scene.clone(),
            ground.physics,
            &wld_bytes,
            spawned,
            vfs,
            id,
            difficulty,
        );
        stop_if_given_up();
        let particles = particles
            .zip(vfs)
            .map(|(particles, vfs)| particles.begun_anew(&scene, session.gameplay(), vfs));
        stop_if_given_up();
        Ok(LoadedLevel {
            physics: build_static(&LevelScene::test_room()).map_err(|e| e.to_string())?,
            scene,
            textures: Vec::new(),
            wld_bytes,
            prepared: Some(Box::new(Prepared { session, particles })),
        })
    }

    /// Whether the last level was loaded with the crumbs level `level` ([`Self::set_crumbs_level`]).
    pub(crate) fn crumbs_level_is(&self, level: Option<u8>) -> bool {
        self.game
            .as_ref()
            .is_none_or(|game| game.crumbs_level() == level)
    }

    /// The options screen's crumbs level, for the levels loaded from now on.
    pub(crate) fn set_crumbs_level(&self, level: Option<u8>) {
        if let Some(game) = self.game.as_ref() {
            game.set_crumbs_level(level);
        }
    }

    /// The scene of the level `id` and, for an install's level, its raw `.wld` bytes
    /// ([`GameData::load_world`]).
    fn scene(
        &self,
        id: &str,
        spawn: bool,
        progress: &mut dyn FnMut(LoadProgress),
    ) -> Result<LoadedWorld, String> {
        if id == TEST_ROOM_ID {
            return Ok(LoadedWorld {
                scene: LevelScene::test_room(),
                wld_bytes: Vec::new(),
                spawned: None,
            });
        }
        let game = self
            .game
            .as_ref()
            .ok_or_else(|| "there is no game data".to_string())?;
        let level = game
            .find(id)
            .ok_or_else(|| format!("no level named '{id}'"))?;
        game.load_world(level, spawn, progress)
    }

    /// The textures of the level `id` read again from the install (T02-021), in the order of its scene's: for the
    /// GPU, which dropped them (a device rebuild), after the CPU copies were dropped once they were uploaded. The
    /// level is loaded again for them (the load is deterministic, so the order is the same); empty when it fails.
    pub(crate) fn reload_textures(&self, id: &str) -> Vec<TextureData> {
        let started = std::time::Instant::now();
        let crew = Crew::new(crate::load_ahead::worker_count());
        match crew.scope(|| self.scene(id, false, &mut |_| {})) {
            Ok(LoadedWorld { mut scene, .. }) => {
                let textures = scene.take_textures();
                tracing::info!(
                    level = id,
                    textures = textures.len(),
                    ms = started.elapsed().as_millis(),
                    "textures read again for the GPU"
                );
                textures
            }
            Err(e) => {
                tracing::warn!(level = id, error = %e, "textures not read again: drawn white");
                Vec::new()
            }
        }
    }

    /// The mounted install, when there is game data (T04-049: the player's view-model weapon reads its `.ep`
    /// and `.mdl` files straight from it, outside any level).
    pub(crate) fn vfs(&self) -> Option<&dyn Vfs> {
        self.game.as_ref().map(GameData::vfs)
    }

    /// The loose files watched in the developer mode (T02-011b).
    pub(crate) fn loose(&self) -> Option<&ss2_vfs::LooseContent> {
        self.game.as_ref().and_then(GameData::loose)
    }

    /// The language folder the install's long texts are read from ([`GameData::set_locale`]).
    pub(crate) fn set_locale(&self, locale: &str) {
        if let Some(game) = &self.game {
            game.set_locale(locale);
        }
    }

    /// The mods this run plays with (T13-001b), none without game data.
    pub(crate) fn mods(&self) -> Option<&crate::mod_choice::ModsInUse> {
        self.game.as_ref().map(GameData::mods)
    }

    /// The mounted install to hand to another thread (the sound bank), when there is game data.
    pub(crate) fn shared_vfs(&self) -> Option<std::sync::Arc<dyn Vfs>> {
        self.game.as_ref().map(GameData::shared_vfs)
    }

    /// The estimated time of the level `id` in seconds (`ETA` of its `.nfo`), 0 without one.
    pub(crate) fn par_seconds(&self, id: &str) -> u32 {
        let read = || {
            let game = self.game.as_ref()?;
            let level = game.levels().iter().find(|l| l.id == id)?;
            let nfo = ss2_vfs::Nfo::parse(&game.vfs().read(&level.nfo).ok()?).ok()?;
            ss2_game::level_statistics::seconds_of_hms(nfo.get("ETA")?)
        };
        read().unwrap_or(0)
    }

    /// The episode level `id` belongs to (T10-157): the folder above the level's own, when a
    /// file beside it, `<folder>.nfo`, describes it; with the episode's name.
    pub(crate) fn episode_of(&self, id: &str) -> Option<(String, String)> {
        let game = self.game.as_ref()?;
        let level = game.levels().iter().find(|l| l.id == id)?;
        let (own, _) = level.nfo.as_str().rsplit_once('/')?;
        let (folder, _) = own.rsplit_once('/')?;
        let path = ss2_vfs::VfsPath::new(&format!("{folder}.nfo")).ok()?;
        let nfo = ss2_vfs::Nfo::parse(&game.vfs().read(&path).ok()?).ok()?;
        if nfo.kind.as_deref() != Some("EPISODE") {
            return None;
        }
        Some((folder.to_string(), self.said(nfo.get("NAME")?)))
    }

    /// The movies the `.nfo` of level `id` names (`EPISODE_MOVIE`, `INTRO_MOVIE`, `OUTRO_MOVIE`); none for a level that is not
    /// the install's or names none.
    pub(crate) fn movies_of(&self, id: &str) -> crate::app::movies::LevelMovies {
        let read = || {
            let game = self.game.as_ref()?;
            let level = game.levels().iter().find(|l| l.id == id)?;
            let nfo = ss2_vfs::Nfo::parse(&game.vfs().read(&level.nfo).ok()?).ok()?;
            let key = |name: &str| {
                nfo.get(name)
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
            };
            Some(crate::app::movies::LevelMovies {
                episode: key("EPISODE_MOVIE"),
                intro: key("INTRO_MOVIE"),
                outro: key("OUTRO_MOVIE"),
            })
        };
        read().unwrap_or_default()
    }

    /// The level's `.nfo` `NAME` as it is written, text key and all, so it can be translated; empty for a level that
    /// is not the install's.
    pub(crate) fn tagged_name_of(&self, id: &str) -> String {
        self.game
            .as_ref()
            .and_then(|game| game.levels().iter().find(|l| l.id == id))
            .map(|level| level.name.clone())
            .unwrap_or_default()
    }

    /// The description text of the level `id` (its `.dsc` next to its `.nfo`, T10-052), empty without one.
    pub(crate) fn description_of(&self, id: &str) -> String {
        self.game
            .as_ref()
            .map(|game| game.description_of(id))
            .unwrap_or_default()
    }

    /// The loading picture the level's `.nfo` names (`LOADING_SCREEN`), empty when it names none; `None` for a
    /// level that is not the install's.
    pub(crate) fn loading_picture(&self, id: &str) -> Option<String> {
        let game = self.game.as_ref()?;
        let level = game.levels().iter().find(|l| l.id == id)?;
        let nfo = ss2_vfs::Nfo::parse(&game.vfs().read(&level.nfo).ok()?).ok()?;
        Some(nfo.get("LOADING_SCREEN").unwrap_or_default().to_string())
    }

    /// The model that stands on the loading screen of level `id` (T10-046); `None` when its `.nfo` names none.
    pub(crate) fn loading_model(&self, id: &str) -> Option<crate::loading_model::ModelInfo> {
        let game = self.game.as_ref()?;
        let level = game.levels().iter().find(|l| l.id == id)?;
        let nfo = ss2_vfs::Nfo::parse(&game.vfs().read(&level.nfo).ok()?).ok()?;
        crate::loading_model::ModelInfo::read(&nfo)
    }

    /// The display name of `id`.
    pub(crate) fn name_of(&self, id: &str) -> String {
        self.entries()
            .into_iter()
            .find(|e| e.id == id)
            .map(|e| if e.label.is_empty() { e.id } else { e.label })
            .unwrap_or_else(|| id.to_string())
    }
}

/// The text to show for a level `.nfo` `NAME`. Many are text keys written `TTRS:<key>=<text>`; until there is a
/// localization table (none is specified yet) the text after the first `=` is shown, which is what the data
/// suggests is the default text. Other names are shown as they are; an empty result falls back to the id later.
pub(crate) fn display_name(name: &str) -> &str {
    match name
        .strip_prefix("TTRS:")
        .and_then(|rest| rest.split_once('='))
    {
        Some((_, text)) => text.trim(),
        None => name.trim(),
    }
}

/// What a game that ended gives the loading thread for the next one in the same level (T02-049).
pub(crate) struct Played {
    pub(crate) session: PlaySession,
    pub(crate) particles: Option<LevelParticles>,
}

enum Message {
    Progress(LoadProgress),
    Done(Box<LoadResult>),
}

/// A level being loaded on a worker thread.
pub(crate) struct Loading {
    /// What the level is built at.
    #[cfg(test)]
    pub(crate) difficulty: Difficulty,
    /// What the screen calls it.
    pub(crate) name: String,
    /// Its id, to load it again (T02-021: "Restart Level", or its textures after a GPU device rebuild).
    pub(crate) id: String,
    rx: Receiver<Message>,
    tracker: LoadingTracker,
    stages: [StageId; 4],
    /// The last count reported for each stage (the tracker takes increments).
    reported: [u64; 4],
    /// The worker's result, held until the bar has been shown full.
    result: Option<Box<LoadResult>>,
    /// The threads of the load, to give it up (T02-048).
    crew: Crew,
    /// The rest of the game before, when it was in this same level and only a new session is made for it (T02-049).
    pub(crate) kept: Option<Box<crate::app::again::Kept>>,
    /// Until when the loading screen stands, whatever is there before ([`Self::show_for`]).
    shown_until: Option<Instant>,
}

impl Loading {
    /// Start loading `id` from `levels` on a new thread.
    pub(crate) fn start(levels: Arc<Levels>, id: &str, difficulty: Difficulty) -> Self {
        Self::start_with(levels, id, difficulty, None)
    }

    /// Start another game in the level `id`, which has just been played (T02-049): `played` is the loading thread's,
    /// `kept` waits here for the level to be entered. When it fails, the level is still to be loaded ([`Self::start`]).
    pub(crate) fn start_again(
        levels: Arc<Levels>,
        id: &str,
        difficulty: Difficulty,
        played: Played,
        kept: Box<crate::app::again::Kept>,
    ) -> Self {
        let mut loading = Self::start_with(levels, id, difficulty, Some(played));
        loading.kept = Some(kept);
        loading
    }

    fn start_with(
        levels: Arc<Levels>,
        id: &str,
        difficulty: Difficulty,
        played: Option<Played>,
    ) -> Self {
        let (tx, rx) = channel();
        let name = levels.name_of(id);
        let worker_id = id.to_string();
        // The same number of threads as read ahead for the entry (T02-047), which begins when these have ended.
        let crew = Crew::new(crate::load_ahead::worker_count());
        let loader = crew.clone();
        std::thread::Builder::new()
            .name(format!("load {id}"))
            .spawn(move || {
                let progress_tx = tx.clone();
                let result = loader.run(|| {
                    let mut progress = |p| {
                        let _ = progress_tx.send(Message::Progress(p));
                    };
                    match played {
                        Some(played) => {
                            levels.load_again(&worker_id, difficulty, played, &mut progress)
                        }
                        None => levels.load_to_play(&worker_id, difficulty, &mut progress),
                    }
                });
                // Given up: nobody waits for it.
                if let Ok(result) = result {
                    let _ = tx.send(Message::Done(Box::new(result)));
                }
            })
            .map(drop)
            .unwrap_or_else(|e| tracing::error!("cannot start the loading thread: {e}"));
        let mut tracker = LoadingTracker::new();
        let mut stage = |name, weight| {
            tracker
                .add_stage(name, weight)
                .expect("the stage weights are positive and finite")
        };
        let stages = [
            stage("Reading the world", 1.0),
            stage("Reading models", 4.0),
            stage("Reading textures", 4.0),
            stage("Building collision", 1.0),
        ];
        Self {
            name,
            id: id.to_string(),
            rx,
            tracker,
            stages,
            reported: [0; 4],
            result: None,
            crew,
            #[cfg(test)]
            difficulty,
            kept: None,
            shown_until: None,
        }
    }

    /// Hold a level that is there sooner than `least` from now until then: a loading screen that is gone at once is a
    /// flash and not a picture.
    pub(crate) fn show_for(&mut self, least: Duration) {
        self.shown_until = Some(Instant::now() + least);
    }

    fn index(s: LoadStage) -> usize {
        match s {
            LoadStage::World => 0,
            LoadStage::Models => 1,
            LoadStage::Textures => 2,
            LoadStage::Collision => 3,
        }
    }

    /// Take what the worker reported, advance the bar by `dt` seconds, and return the result once it is done:
    /// a loaded level one call after it arrived, with the bar full in between, so that the full bar is on the
    /// screen while the level is entered.
    pub(crate) fn poll(&mut self, dt: f32) -> Option<LoadResult> {
        if self.result.is_some() {
            if self.shown_until.is_some_and(|until| Instant::now() < until) {
                return None;
            }
            return self.result.take().map(|r| *r);
        }
        while self.result.is_none() {
            match self.rx.try_recv() {
                Ok(Message::Progress(p)) => {
                    let i = Self::index(p.stage);
                    // Every stage before this one is complete.
                    for earlier in &self.stages[..i] {
                        self.tracker.finish(*earlier);
                    }
                    let stage = self.stages[i];
                    self.tracker.set_total(stage, u64::from(p.total.max(1)));
                    let done = u64::from(p.done);
                    self.tracker
                        .advance(stage, done.saturating_sub(self.reported[i]));
                    self.reported[i] = self.reported[i].max(done);
                    if p.total == 0 || p.done >= p.total {
                        self.tracker.finish(stage);
                    }
                }
                Ok(Message::Done(result)) => {
                    if result.is_err() {
                        return Some(*result);
                    }
                    for stage in self.stages {
                        self.tracker.finish(stage);
                    }
                    self.result = Some(result);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Some(Err("the loading thread stopped without a result".into()));
                }
            }
        }
        // A loaded level: the bar goes to its end at once, not at its own pace.
        let dt = if self.result.is_some() { 60.0 } else { dt };
        self.tracker.update(dt);
        None
    }

    /// The bar's displayed share, 0 to 1.
    pub(crate) fn displayed(&self) -> f32 {
        self.tracker.displayed()
    }
}

impl Drop for Loading {
    /// Leaving the loading screen, or another load, gives this one up: its threads end after the file they are at.
    fn drop(&mut self) {
        self.crew.give_up();
    }
}

const HINT: Color = Color([0.85, 0.85, 0.9, 1.0]);

/// The developer's line of help while flying (the level and the keys). The game's own text over the world,
/// the respawn line and the power-ups included, is the HUD's (`ss2_ui::hud`, in the game's fonts).
pub(crate) fn draw_hud(out: &mut DrawList, level: &str, flying: bool) {
    out.clear();
    if !flying {
        return;
    }
    out.texts.push(TextRun {
        pos: Vec2 {
            x: 24.0,
            y: CANVAS_H - 56.0,
        },
        text: Cow::Owned(format!(
            "{level}  |  FLY  |  WASD move, mouse look, Space jump, F walk, Shift fast, Esc pause"
        )),
        size: 26.0,
        color: HINT,
        align: TextAlign::Left,
        wrap: None,
        spans: Vec::new(),
    });
}

#[cfg(test)]
#[path = "first_half_tests.rs"]
mod first_half_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn wait(loading: &mut Loading) -> LoadResult {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(result) = loading.poll(0.016) {
                return result;
            }
            assert!(Instant::now() < until, "loading never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// T03-101: a loading thread that panics drops its end of the channel; the frame must hear that and not wait for a level that
    /// will never come (the screen would stay on the loading bar for good).
    #[test]
    fn a_loading_thread_that_died_is_an_error_and_not_a_wait_for_ever() {
        let mut loading = Loading::start(
            Arc::new(Levels::new(None)),
            TEST_ROOM_ID,
            Difficulty::Normal,
        );
        // The worker is replaced by one that ended in a panic: its channel has no sender left.
        let (sender, dead) = channel();
        drop(sender);
        loading.rx = dead;
        let result = loading.poll(0.016).expect("an answer at once");
        let error = result.err().expect("an error");
        assert!(error.contains("stopped without a result"), "{error}");
    }

    /// Leaving the loading screen gives the load up: its thread ends after the file it is at, instead of making a level
    /// nobody will play (T02-048).
    #[test]
    fn a_load_nobody_waits_for_ends_after_the_file_it_is_at() {
        /// Holds the reader of the world until it is let go, and counts the models read.
        struct Gate {
            files: ss2_vfs::MemoryVfs,
            reached: std::sync::mpsc::Sender<()>,
            go: std::sync::Mutex<Receiver<()>>,
            models: AtomicUsize,
        }

        impl Vfs for Gate {
            fn stat(&self, path: &ss2_vfs::VfsPath) -> ss2_core::Result<ss2_vfs::Stat> {
                self.files.stat(path)
            }

            fn open(
                &self,
                path: &ss2_vfs::VfsPath,
            ) -> ss2_core::Result<Box<dyn ss2_vfs::ReadSeek>> {
                if path.as_str().ends_with(".wld") {
                    self.reached.send(()).unwrap();
                    self.go.lock().unwrap().recv().unwrap();
                } else if path.as_str().ends_with(".mdl") {
                    self.models.fetch_add(1, Ordering::Relaxed);
                }
                self.files.open(path)
            }

            fn list(&self, dir: &ss2_vfs::VfsPath) -> ss2_core::Result<Vec<ss2_vfs::DirEntry>> {
                self.files.list(dir)
            }
        }

        for leave in [false, true] {
            let (reached, at_the_world) = channel();
            let (go, wait_for_go) = channel();
            let vfs = Arc::new(Gate {
                files: box_level(),
                reached,
                go: std::sync::Mutex::new(wait_for_go),
                models: AtomicUsize::new(0),
            });
            let levels = Arc::new(Levels::new(Some(GameData::from_vfs(vfs.clone()).unwrap())));
            let loading = Loading::start(levels.clone(), "box", Difficulty::Normal);
            at_the_world.recv().unwrap();
            let kept = if leave {
                drop(loading);
                None
            } else {
                Some(loading)
            };
            go.send(()).unwrap();
            // The loading thread holds the levels as long as it runs.
            let since = std::time::Instant::now();
            while Arc::strong_count(&levels) > 1 {
                assert!(since.elapsed() < Duration::from_secs(60), "it runs on");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(vfs.models.load(Ordering::Relaxed) == 0, leave);
            drop(kept);
        }
    }

    #[test]
    fn a_session_made_on_the_loading_thread_is_the_one_made_in_place() {
        let dir = ss2_testkit::require_game_data!();
        let levels = Levels::new(Some(GameData::open(&dir).unwrap()));
        let id = "1_2_approachingvillage";
        let hard = Difficulty::Hard;
        let prepared = levels
            .load_to_play(id, hard, &mut |_| {})
            .unwrap()
            .prepared
            .unwrap();
        let level = levels.load(id, &mut |_| {}).unwrap();
        let in_place = build_session(
            level.scene,
            level.physics,
            &level.wld_bytes,
            None,
            levels.vfs(),
            id,
            hard,
        );
        let mut loaded = prepared.session;
        let mut in_place = in_place;
        loaded.respawn();
        in_place.respawn();
        assert_eq!(
            loaded.gameplay().puppet_kinds(),
            in_place.gameplay().puppet_kinds()
        );
        assert!(loaded.save_state().unwrap() == in_place.save_state().unwrap());
    }

    /// Counts the reads of world files.
    struct WorldReads {
        files: ss2_vfs::MemoryVfs,
        worlds: AtomicUsize,
    }

    impl Vfs for WorldReads {
        fn stat(&self, path: &ss2_vfs::VfsPath) -> ss2_core::Result<ss2_vfs::Stat> {
            self.files.stat(path)
        }

        fn open(&self, path: &ss2_vfs::VfsPath) -> ss2_core::Result<Box<dyn ss2_vfs::ReadSeek>> {
            if path.as_str().ends_with(".wld") {
                self.worlds.fetch_add(1, Ordering::Relaxed);
            }
            self.files.open(path)
        }

        fn list(&self, dir: &ss2_vfs::VfsPath) -> ss2_core::Result<Vec<ss2_vfs::DirEntry>> {
            self.files.list(dir)
        }
    }

    /// The files of a level "box", the synthetic world of the fuzz seeds: static models, a spawn marker and a chapter.
    fn box_level() -> ss2_vfs::MemoryVfs {
        let seeds = ss2_fuzzkit::TARGETS
            .iter()
            .find(|t| t.name == "format_wld")
            .map(|t| (t.seeds)())
            .unwrap();
        let world = seeds[0].bytes.clone();
        let folder = "content/serioussam2/levels/a/box";
        let mut files = ss2_vfs::MemoryVfs::new();
        files.insert(&format!("{folder}/box.wld"), world).unwrap();
        files
            .insert(
                &format!("{folder}/box.nfo"),
                b"LEVEL\nNAME = \"Box\"\n".to_vec(),
            )
            .unwrap();
        files
    }

    #[test]
    fn a_level_load_reads_its_world_once_and_gives_the_same_session() {
        let vfs = Arc::new(WorldReads {
            files: box_level(),
            worlds: AtomicUsize::new(0),
        });
        let levels = Levels::new(Some(GameData::from_vfs(vfs.clone()).unwrap()));
        let hard = Difficulty::Hard;

        let prepared = levels.load_to_play("box", hard, &mut |_| {}).unwrap();
        assert_eq!(vfs.worlds.load(Ordering::Relaxed), 1);

        // The old way: the entities spawned from the bytes, by the session itself.
        let level = levels.load("box", &mut |_| {}).unwrap();
        assert_eq!(*prepared.scene, *level.scene);
        let mut in_place = build_session(
            level.scene,
            level.physics,
            &level.wld_bytes,
            None,
            levels.vfs(),
            "box",
            hard,
        );
        let mut shared = prepared.prepared.unwrap().session;
        shared.respawn();
        in_place.respawn();
        assert!(!shared.gameplay().player_starts().is_empty());
        assert!(shared.save_state().unwrap() == in_place.save_state().unwrap());
    }

    #[test]
    fn without_game_data_only_the_test_room_is_listed_and_it_loads() {
        let levels = Arc::new(Levels::new(None));
        let entries = levels.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, TEST_ROOM_ID);
        assert_eq!(levels.name_of(TEST_ROOM_ID), "Test room");
        let mut loading = Loading::start(levels.clone(), TEST_ROOM_ID, Difficulty::default());
        assert_eq!(loading.name, "Test room");
        assert_eq!(loading.id, TEST_ROOM_ID);
        let level = wait(&mut loading).unwrap();
        assert_eq!(level.scene.name, "test room");
        assert!(
            level.wld_bytes.is_empty(),
            "the procedural test room has no .wld file"
        );
        // T02-021: the texels are apart from the scene, which keeps white stand-ins in their place.
        let room = LevelScene::test_room();
        assert_eq!(level.textures, room.textures);
        assert_eq!(level.scene.textures.len(), room.textures.len());
        assert!(level.scene.memory().textures < room.memory().textures);
        assert_eq!(levels.reload_textures(TEST_ROOM_ID), room.textures);
        assert!(
            loading.displayed() > 0.99,
            "the level is handed over once the bar is full"
        );
    }

    #[test]
    fn an_unknown_level_fails_with_its_name() {
        let levels = Arc::new(Levels::new(None));
        let mut loading = Loading::start(levels, "1_1_jungle", Difficulty::default());
        let Err(err) = wait(&mut loading) else {
            panic!("an unknown level must not load");
        };
        assert!(err.contains("no game data"), "{err}");
    }

    #[test]
    fn the_install_levels_come_first_and_load() {
        let dir = ss2_testkit::require_game_data!();
        let levels = Arc::new(Levels::new(Some(GameData::open(&dir).unwrap())));
        let entries = levels.entries();
        assert_eq!(entries.len(), 58 + 1);
        assert_eq!(entries.last().map(|e| e.id.as_str()), Some(TEST_ROOM_ID));
        let mut loading = Loading::start(levels, "dm_dockingbay", Difficulty::default());
        let level = wait(&mut loading).unwrap();
        assert!(!level.scene.instances.is_empty());
        assert!(
            !level.wld_bytes.is_empty(),
            "the real level's own .wld bytes"
        );
    }

    #[test]
    fn a_shown_name_is_in_the_language_in_force_and_an_untagged_one_stays() {
        let levels = Levels::new(None);
        let mut table = ss2_ui::l10n::StringTable::new();
        table.add_table("1_1.Name=DSCHUNGEL\n");
        assert_eq!(levels.said("TTRS:1_1.Name=JUNGLE"), "JUNGLE");
        levels.set_strings(table);
        assert_eq!(levels.said(" TTRS:1_1.Name=JUNGLE "), "DSCHUNGEL");
        assert_eq!(levels.said("A=B Yard"), "A=B Yard");
    }

    #[test]
    fn text_keys_show_their_default_text() {
        assert_eq!(display_name("TTRS:1_1_Mdigbo_Jungle.Name=JUNGLE"), "JUNGLE");
        assert_eq!(display_name("TTRS:a=b=c"), "b=c", "only the first = splits");
        assert_eq!(display_name("TTRS:no_text"), "TTRS:no_text");
        assert_eq!(display_name(" Docking Bay "), "Docking Bay");
        assert_eq!(
            display_name("TTRS:k="),
            "",
            "empty: the picker shows the id"
        );
    }

    #[test]
    fn the_debug_text_is_there_only_while_flying() {
        let mut list = DrawList::default();
        draw_hud(&mut list, "Jungle", true);
        assert!(list.texts[0].text.contains("Jungle") && list.texts[0].text.contains("FLY"));
        draw_hud(&mut list, "Jungle", false);
        assert!(list.texts.is_empty(), "the game's text is the HUD's");
    }
}
