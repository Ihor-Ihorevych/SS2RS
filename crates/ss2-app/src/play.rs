//! The play scene's parts that need no window (T03-037): where levels come from, loading one on a worker thread
//! with a progress bar, and the line of help drawn over the game.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use ss2_physics::query::QueryWorld;
use ss2_render_api::scene_data::TextureData;
use ss2_ui::level_select::PickerEntry;
use ss2_ui::loading::{LoadingTracker, StageId};
use ss2_ui::{CANVAS_H, CANVAS_W, Color, DrawList, Quad, Rect, TextAlign, TextRun, Vec2, theme};
use ss2_vfs::Vfs;
use ss2_world::collision::build_static;
use ss2_world::scene::{LevelScene, LoadProgress, LoadStage};

use crate::level_session::GameData;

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
}

type LoadResult = Result<LoadedLevel, String>;

/// The levels the picker offers: the install's, if there is one, and the test room.
pub(crate) struct Levels {
    game: Option<GameData>,
}

impl Levels {
    /// Levels from `game` (none when there is no install) plus the test room.
    pub(crate) fn new(game: Option<GameData>) -> Self {
        Self { game }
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
    pub(crate) fn load(&self, id: &str, progress: &mut dyn FnMut(LoadProgress)) -> LoadResult {
        // T09-001: the level's own raw `.wld` bytes, re-read alongside the already-parsed scene,
        // so the caller can spawn the level's gameplay entities (`PlaySession::spawn_gameplay_entities`)
        // on top of it. The procedural test room has no `.wld` file, hence no bytes.
        let (mut scene, wld_bytes) = self.scene(id, progress)?;
        // T02-021: the texels leave the scene, to be dropped once they are on the GPU.
        let textures = scene.take_textures();
        let scene = Arc::new(scene);
        progress(LoadProgress {
            stage: LoadStage::Collision,
            done: 0,
            total: 1,
        });
        let physics = build_static(&scene).map_err(|e| format!("collision of {id}: {e}"))?;
        progress(LoadProgress {
            stage: LoadStage::Collision,
            done: 1,
            total: 1,
        });
        Ok(LoadedLevel {
            scene,
            textures,
            physics,
            wld_bytes,
        })
    }

    /// The scene of the level `id` and, for an install's level, its raw `.wld` bytes.
    fn scene(
        &self,
        id: &str,
        progress: &mut dyn FnMut(LoadProgress),
    ) -> Result<(LevelScene, Vec<u8>), String> {
        if id == TEST_ROOM_ID {
            return Ok((LevelScene::test_room(), Vec::new()));
        }
        let game = self
            .game
            .as_ref()
            .ok_or_else(|| "there is no game data".to_string())?;
        let level = game
            .find(id)
            .ok_or_else(|| format!("no level named '{id}'"))?;
        game.load_scene(level, progress)
    }

    /// The textures of the level `id` read again from the install (T02-021), in the order of its scene's: for the
    /// GPU, which dropped them (a device rebuild), after the CPU copies were dropped once they were uploaded. The
    /// level is loaded again for them (the load is deterministic, so the order is the same); empty when it fails.
    pub(crate) fn reload_textures(&self, id: &str) -> Vec<TextureData> {
        let started = std::time::Instant::now();
        match self.scene(id, &mut |_| {}) {
            Ok((mut scene, _)) => {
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

    /// The mounted install to hand to another thread (the sound bank), when there is game data.
    pub(crate) fn shared_vfs(&self) -> Option<std::sync::Arc<dyn Vfs>> {
        self.game.as_ref().map(GameData::shared_vfs)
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

enum Message {
    Progress(LoadProgress),
    Done(Box<LoadResult>),
}

/// A level being loaded on a worker thread.
pub(crate) struct Loading {
    /// What the screen calls it.
    pub(crate) name: String,
    /// Its id, to load it again (T02-021: "Restart Level", or its textures after a GPU device rebuild).
    pub(crate) id: String,
    rx: Receiver<Message>,
    tracker: LoadingTracker,
    stages: [StageId; 4],
    /// The last count reported for each stage (the tracker takes increments).
    reported: [u64; 4],
}

impl Loading {
    /// Start loading `id` from `levels` on a new thread.
    pub(crate) fn start(levels: Arc<Levels>, id: &str) -> Self {
        let (tx, rx) = channel();
        let name = levels.name_of(id);
        let worker_id = id.to_string();
        std::thread::Builder::new()
            .name(format!("load {id}"))
            .spawn(move || {
                let progress_tx = tx.clone();
                let result = levels.load(&worker_id, &mut |p| {
                    let _ = progress_tx.send(Message::Progress(p));
                });
                let _ = tx.send(Message::Done(Box::new(result)));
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
        }
    }

    fn index(s: LoadStage) -> usize {
        match s {
            LoadStage::World => 0,
            LoadStage::Models => 1,
            LoadStage::Textures => 2,
            LoadStage::Collision => 3,
        }
    }

    /// Take what the worker reported, advance the bar by `dt` seconds, and return the result once it is done.
    pub(crate) fn poll(&mut self, dt: f32) -> Option<LoadResult> {
        let mut done = None;
        loop {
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
                    if result.is_ok() {
                        for stage in self.stages {
                            self.tracker.finish(stage);
                        }
                    }
                    done = Some(*result);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    done = Some(Err("the loading thread stopped without a result".into()));
                    break;
                }
            }
        }
        self.tracker.update(dt);
        done
    }

    /// The loading screen: the level's name, a bar and the current stage.
    pub(crate) fn draw(&self, out: &mut DrawList) {
        out.clear();
        let w = 900.0;
        let x = (CANVAS_W - w) / 2.0;
        let y = CANVAS_H * 0.55;
        out.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: y - 140.0,
            },
            text: Cow::Owned(format!("Loading {}", self.name)),
            size: 52.0,
            color: theme::TEXT,
            align: TextAlign::Center,
        });
        out.quads.push(Quad {
            rect: Rect { x, y, w, h: 24.0 },
            color: theme::TRACK,
        });
        out.quads.push(Quad {
            rect: Rect {
                x,
                y,
                w: w * self.tracker.displayed().clamp(0.0, 1.0),
                h: 24.0,
            },
            color: theme::FOCUSED,
        });
        if let Some(status) = self.tracker.status() {
            out.texts.push(TextRun {
                pos: Vec2 {
                    x: CANVAS_W / 2.0,
                    y: y + 48.0,
                },
                text: Cow::Owned(status),
                size: 30.0,
                color: HINT,
                align: TextAlign::Center,
            });
        }
    }

    /// The bar's displayed share, 0 to 1.
    #[cfg(test)]
    pub(crate) fn displayed(&self) -> f32 {
        self.tracker.displayed()
    }
}

const HINT: Color = Color([0.85, 0.85, 0.9, 1.0]);

/// The developer text over the game: the line of help (the level, the mode and the keys), the power-ups line
/// (T09-049, `ss2_game::play::PlaySession::active_power_ups`: one `NAME Ns` entry per active power-up, nothing
/// when none are active; T09-060 replaces it with icons), a "YOU DIED" line while `just_died` (cosmetic only: the
/// respawn has already happened by the time this is drawn, `ss2_game::play::PlaySession::just_died`) and a
/// "LEVEL COMPLETE" line during the exit hold (T09-025b). Health, armour, ammunition, lives and score are the
/// HUD's own (T10-003, `ss2_ui::hud`), drawn as the original draws them.
/// What the HUD shows when the campaign ends (T09-020g).
pub(crate) const THE_END: &str = "THE END";

pub(crate) fn draw_hud(
    out: &mut DrawList,
    level: &str,
    flying: bool,
    power_ups: &[(&str, f32)],
    just_died: bool,
    level_complete: bool,
    the_end: bool,
) {
    out.clear();
    let mode = if flying { "FLY" } else { "WALK" };
    out.texts.push(TextRun {
        pos: Vec2 {
            x: 24.0,
            y: CANVAS_H - 56.0,
        },
        text: Cow::Owned(format!(
            "{level}  |  {mode}  |  WASD move, mouse look, Space jump, F fly, Shift fast, Esc pause"
        )),
        size: 26.0,
        color: HINT,
        align: TextAlign::Left,
    });
    // T09-049: one "NAME Ns" entry per active power-up (`docs/re/hud-classes-simple.md`'s own
    // `CPowerUpHudElement`: "the remaining seconds as text") — nothing drawn while none are
    // active.
    if !power_ups.is_empty() {
        let line = power_ups
            .iter()
            .map(|(name, seconds_left)| format!("{name} {seconds_left:.0}s"))
            .collect::<Vec<_>>()
            .join("   ");
        out.texts.push(TextRun {
            pos: Vec2 {
                x: 24.0,
                y: CANVAS_H - 128.0,
            },
            text: Cow::Owned(line),
            size: 26.0,
            color: theme::FOCUSED,
            align: TextAlign::Left,
        });
    }
    if just_died {
        out.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: CANVAS_H * 0.4,
            },
            text: Cow::Borrowed("YOU DIED"),
            size: 64.0,
            color: Color([0.85, 0.15, 0.15, 1.0]),
            align: TextAlign::Center,
        });
    }
    // T09-025b: the exit-trigger hold (`App::advance`'s own `exit_hold`), drawn while it counts
    // down to the actual transition — the "Level complete" hook's HUD half (the log line is the
    // other half, `App::advance`).
    if level_complete {
        out.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: CANVAS_H * 0.4,
            },
            text: Cow::Borrowed("LEVEL COMPLETE"),
            size: 64.0,
            color: Color([0.25, 0.85, 0.35, 1.0]),
            align: TextAlign::Center,
        });
    }
    // T09-020g: the end of the campaign (`macTheEndSequence`), a stand-in for the outro movie,
    // the statistics screen and the ending movie with the credits, none of which is played yet.
    if the_end {
        out.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: CANVAS_H * 0.4,
            },
            text: Cow::Borrowed(THE_END),
            size: 64.0,
            color: Color([0.95, 0.8, 0.3, 1.0]),
            align: TextAlign::Center,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    #[test]
    fn without_game_data_only_the_test_room_is_listed_and_it_loads() {
        let levels = Arc::new(Levels::new(None));
        let entries = levels.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, TEST_ROOM_ID);
        assert_eq!(levels.name_of(TEST_ROOM_ID), "Test room");
        let mut loading = Loading::start(levels.clone(), TEST_ROOM_ID);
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
        for _ in 0..200 {
            loading.poll(0.05);
        }
        assert!(loading.displayed() > 0.99, "the bar runs to the end");
        let mut list = DrawList::default();
        loading.draw(&mut list);
        assert!(list.texts.iter().any(|t| t.text.contains("Test room")));
        assert_eq!(list.quads.len(), 2, "the track and the bar");
    }

    #[test]
    fn an_unknown_level_fails_with_its_name() {
        let levels = Arc::new(Levels::new(None));
        let mut loading = Loading::start(levels, "1_1_jungle");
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
        let mut loading = Loading::start(levels, "dm_dockingbay");
        let level = wait(&mut loading).unwrap();
        assert!(!level.scene.instances.is_empty());
        assert!(
            !level.wld_bytes.is_empty(),
            "the real level's own .wld bytes"
        );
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
    fn the_debug_text_names_the_level_and_the_mode() {
        let mut list = DrawList::default();
        draw_hud(&mut list, "Jungle", true, &[], false, false, false);
        assert!(list.texts[0].text.contains("Jungle") && list.texts[0].text.contains("FLY"));
        draw_hud(&mut list, "Jungle", false, &[], false, false, false);
        assert_eq!(list.texts.len(), 1, "cleared first, the help line only");
        assert!(list.texts[0].text.contains("WALK"));
    }

    #[test]
    fn the_debug_text_has_no_vitals_the_hud_draws_them() {
        let mut list = DrawList::default();
        draw_hud(&mut list, "Jungle", false, &[], false, false, false);
        assert!(
            list.texts
                .iter()
                .all(|t| !t.text.contains("HEALTH") && !t.text.contains("ARMOR")),
            "health and armour are drawn by `ss2_ui::hud`"
        );
    }

    #[test]
    fn a_death_message_is_drawn_while_just_died() {
        let mut list = DrawList::default();
        draw_hud(&mut list, "Jungle", false, &[], true, false, false);
        assert!(list.texts.iter().any(|t| t.text == "YOU DIED"));
        draw_hud(&mut list, "Jungle", false, &[], false, false, false);
        assert!(!list.texts.iter().any(|t| t.text == "YOU DIED"));
    }

    /// T09-049: the power-up line, from `PlaySession::active_power_ups`.
    #[test]
    fn the_debug_text_shows_active_power_ups_with_seconds_left() {
        let mut list = DrawList::default();
        draw_hud(
            &mut list,
            "Jungle",
            false,
            &[("SPEED", 42.4), ("INVULNERABILITY", 7.9)],
            false,
            false,
            false,
        );
        let line = &list.texts[1].text;
        assert!(
            line.contains("SPEED") && line.contains("42s") && line.contains("INVULNERABILITY"),
            "{line}"
        );
        draw_hud(&mut list, "Jungle", false, &[], false, false, false);
        assert_eq!(list.texts.len(), 1, "no power-up line when none are active");
    }

    /// T09-025b: the "LEVEL COMPLETE" message while the exit-trigger hold runs.
    #[test]
    fn a_level_complete_message_is_drawn_when_asked() {
        let mut list = DrawList::default();
        draw_hud(&mut list, "Jungle", false, &[], false, true, false);
        assert!(list.texts.iter().any(|t| t.text == "LEVEL COMPLETE"));
        draw_hud(&mut list, "Jungle", false, &[], false, false, false);
        assert!(!list.texts.iter().any(|t| t.text == "LEVEL COMPLETE"));
    }

    /// T09-020g: "THE END" while the campaign's end sequence shows.
    #[test]
    fn the_end_is_drawn_when_the_campaign_ends() {
        let mut list = DrawList::default();
        draw_hud(&mut list, "Mental", false, &[], false, false, true);
        assert!(list.texts.iter().any(|t| t.text == THE_END));
        draw_hud(&mut list, "Mental", false, &[], false, false, false);
        assert!(!list.texts.iter().any(|t| t.text == THE_END));
    }
}
