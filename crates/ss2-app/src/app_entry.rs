//! Entering a level in steps (T03-095): once its files are read, the level still has to go to the GPU, and the models
//! play shows later have to be read. Done in one frame that took a phone half a minute, in which no touch was
//! answered, and Android put up "isn't responding" every five seconds. Here every frame does a [`FRAME_BUDGET`] of it
//! behind the loading screen and the event loop runs in between.
//!
//! Reading and parsing a model needs no renderer, and was most of what the steps took (T02-047): worker threads
//! (`load_ahead.rs`) do it for the steps to come, from the start of the entry, and the steps below find it done where
//! they would have made it; the uploads and the bookkeeping stay on this thread, in the order of the steps. Without
//! workers, or for what a worker did not get to, a step reads for itself.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ss2_game::combat_fx::ProjectileSource;
use ss2_game::debris::destruction_of;
use ss2_platform_api::{InputEvent, KeyCode, PlatformEvent, TouchPhase};
use ss2_render::Renderer;
use ss2_render_api::scene_data::TextureData;
use ss2_ui::{Rect, Vec2};
use ss2_vfs::Vfs;

use super::{Playing, Scene};
use crate::door_render::{DoorDraws, DoorModelCache};
use crate::game_sound::AppAudio;
use crate::item_render::{ItemDraws, ItemModelCache};
use crate::late_steps::LateSteps;
use crate::level_preload::{self, PlayStep};
use crate::level_session::{TextureUpload, upload_world};
use crate::load_ahead::{self, LoadAhead, Plan, Prepared, STALL, Take};
use crate::load_ahead_plans as plans;
use crate::loading_screen::FingerAnswer;
use crate::puppet_render::{PuppetDraws, PuppetModelCache};
use crate::viewmodel::ViewModelCache;

/// How long a frame works on the entry before the picture and the player's input have their turn. A step is not cut, so
/// a frame can take one step longer.
const FRAME_BUDGET: Duration = Duration::from_millis(80);
/// The longest the entry waits for the level's sounds.
const SOUND_WAIT: Duration = Duration::from_secs(5);
/// How many of the level's first pictures are drawn under the loading screen (T03-046): the graphics driver takes in
/// what it was given when it is first drawn with, which held the first picture of play for a tenth of a second.
const COVERED_FRAMES: u8 = 2;
/// The share of the loading bar that reading the level fills; the entry fills the rest.
pub(super) const READING_SHARE: f32 = 0.6;
/// The share of the entry's part of the bar that the textures fill.
const TEXTURE_SHARE: f32 = 0.3;

/// "Please press a key to continue" (T10-046): the original starts a level that is loaded when the player says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartKey {
    /// The level starts by itself.
    Off,
    /// The level is still being entered; it will ask.
    Wanted,
    /// Everything is ready and the screen asks.
    Asked,
}

/// Whether `input` is a press of anything that can be pressed.
fn is_press(input: &InputEvent) -> bool {
    match *input {
        InputEvent::Key {
            key,
            pressed,
            repeat,
        } => pressed && !repeat && key != KeyCode::F12,
        InputEvent::MouseButton { pressed, .. } | InputEvent::GamepadButton { pressed, .. } => {
            pressed
        }
        InputEvent::Touch { phase, .. } => phase == TouchPhase::Started,
        _ => crate::movie_screen::is_skip_input(input),
    }
}

/// How much of the steps' part of the bar the steps before the effects' pictures fill: how many pictures there are is known
/// only once they are looked for.
const BEFORE_PICTURES: f32 = 0.75;

/// The steps' part of the bar, 0 to 1, after one more of them: it was at `bar`, and `left` are still to do. Each step takes
/// its share of what is left of the bar, so that steps which come to light on the way slow it down and never take it back
/// (T10-212).
fn stepped_on(bar: f32, left: &VecDeque<Step>) -> f32 {
    let (end, left) = if left.back() == Some(&Step::Pictures) {
        (BEFORE_PICTURES, left.len() - 1)
    } else {
        (1.0, left.len())
    };
    bar + (end - bar).max(0.0) / (left + 1) as f32
}

/// One thing to read and upload.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    /// A projectile's body, by its source and its parameter file.
    Projectile(ProjectileSource, String),
    /// Read what a model plays and throws as it breaks; its pieces become steps of their own.
    Breaking(String),
    /// The same for the model of a kind of enemy, by its parameter file, and what it sounds like.
    BreakingKind(String),
    Piece(String),
    /// What a hit on the model at a path looks and sounds like (T03-109).
    Surface(String),
    Item(String),
    /// A platform whose slab swings, by its model and the slab's bone (T03-109).
    Hinged(String, String),
    Play(PlayStep),
    /// List the pictures of the effects read so far: they become steps of their own.
    Pictures,
    /// A picture of a particle effect, by its path.
    Picture(String),
    /// Build the pipelines of one more kind of material pass (T05-008); it comes again until there are none left.
    Pipeline,
}

impl Step {
    /// Whether it is done for good once it was: the others look at what there is to do each time.
    fn fills_a_cache(&self) -> bool {
        !matches!(self, Self::Pictures | Self::Picture(_) | Self::Pipeline)
    }

    /// What a worker thread can read for this step ahead of time, and the name it is asked for by (T02-047).
    fn plan(&self) -> Option<(String, Plan)> {
        match self {
            Self::Projectile(_, path) => Some(plans::projectile_plan(path.clone())),
            Self::Breaking(model) => Some(plans::breaking_plan(model.clone())),
            Self::BreakingKind(params) => Some(plans::breaking_kind_plan(params.clone())),
            Self::Piece(model) => Some(plans::piece_plan(model.clone())),
            Self::Surface(model) => Some(plans::surface_plan(model.clone())),
            Self::Item(model) => Some(plans::item_plan(model.clone())),
            Self::Hinged(model, bone) => Some(plans::hinged_plan(model.clone(), bone.clone())),
            Self::Play(step) => plans::play_plan(step),
            Self::Pictures | Self::Picture(_) | Self::Pipeline => None,
        }
    }
}

/// What an entry has read into the caches of the level being played (T02-049): another game in the same level has those
/// caches, and reads only what is not in here.
#[derive(Default)]
pub(super) struct Read {
    /// The steps that were done, each good for as long as the caches it filled.
    steps: BTreeSet<Step>,
    /// The models, in lower case, whose breaking has been read: a piece may break into itself.
    broken: BTreeSet<String>,
}

/// What reading ahead did for an entry, for its log line.
#[derive(Default)]
struct AheadStats {
    /// Steps that found their reading done.
    steps: usize,
    /// Things they found made.
    hits: usize,
    /// Things made that no step asked for.
    left: usize,
    /// How long the main thread waited for the workers.
    waited: Duration,
}

/// What one frame of an entry does besides the loading screen. Making the entry and reading the HUD's pictures are
/// long pieces that cannot be cut, so each has a frame to itself (T02-044): in the frame that takes the loaded level
/// they were the longest of the whole load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Turn {
    /// Nothing: the entry was made this frame.
    Made,
    /// The HUD's pictures.
    Hud,
    /// A frame's share of the steps.
    Work,
}

impl Turn {
    /// The turn of an entry that has had `turns` frames.
    pub(super) fn of(turns: u8) -> Self {
        match turns {
            0 => Self::Made,
            1 => Self::Hud,
            _ => Self::Work,
        }
    }
}

/// A level on its way to the GPU.
pub(super) struct Entry {
    /// The frames it has had, as far as [`Turn::of`] tells them apart.
    turns: u8,
    /// The renderer's world the uploads so far belong to.
    generation: u64,
    /// The level's textures, dropped once they are uploaded.
    textures: Vec<TextureData>,
    upload: Option<TextureUpload>,
    steps: VecDeque<Step>,
    /// The steps listed ahead of the world being on the GPU, which then become [`Self::steps`].
    listed: Option<VecDeque<Step>>,
    /// The install, to read from on other threads, and the threads that read for the steps to come (T02-047).
    shared: Option<Arc<dyn Vfs>>,
    ahead: Option<LoadAhead>,
    /// Since when the step at the front waits for a worker.
    pending_since: Option<Instant>,
    ahead_stats: AheadStats,
    read: Read,
    /// The level is on the GPU as the game before left it: it is put back to how it begins, not uploaded (T02-049).
    again: bool,
    done: usize,
    /// How much of the steps' part of the bar is full ([`stepped_on`]).
    stepped: f32,
    /// Since when only the sounds are waited for.
    waiting: Option<Instant>,
    started: Instant,
    frames: u32,
    longest: (Duration, &'static str),
}

impl Entry {
    /// Start it: the world of `renderer` is emptied.
    pub(super) fn start(
        renderer: &mut Renderer,
        playing: &Playing,
        textures: Vec<TextureData>,
        shared: Option<Arc<dyn Vfs>>,
    ) -> Result<Self, String> {
        let upload = TextureUpload::begin(renderer, playing.session.scene())?;
        Ok(Self {
            textures,
            upload: Some(upload),
            ..Self::empty(renderer, shared)
        })
    }

    /// Start it for another game in the level (T02-049): the world of `renderer` is the level's, played in, and `read` is
    /// in the caches.
    pub(super) fn start_again(
        renderer: &Renderer,
        read: Read,
        shared: Option<Arc<dyn Vfs>>,
    ) -> Self {
        Self {
            read,
            again: true,
            ..Self::empty(renderer, shared)
        }
    }

    fn empty(renderer: &Renderer, shared: Option<Arc<dyn Vfs>>) -> Self {
        Self {
            turns: 0,
            generation: renderer.world_generation(),
            textures: Vec::new(),
            upload: None,
            steps: VecDeque::new(),
            listed: None,
            shared,
            ahead: None,
            pending_since: None,
            ahead_stats: AheadStats::default(),
            read: Read::default(),
            again: false,
            done: 0,
            stepped: 0.0,
            waiting: None,
            started: Instant::now(),
            frames: 0,
            longest: (Duration::ZERO, ""),
        }
    }

    /// Whether its uploads are still there (a GPU device rebuild drops them).
    pub(super) fn belongs_to(&self, renderer: &Renderer) -> bool {
        self.generation == renderer.world_generation()
    }

    /// The textures it holds, for an entry that starts over.
    pub(super) fn into_textures(self) -> Vec<TextureData> {
        self.textures
    }

    /// Whether nothing is left to read or upload.
    fn finished(&self) -> bool {
        self.upload.is_none() && !self.again && self.steps.is_empty()
    }

    /// The loading bar, 0 to 1.
    pub(super) fn displayed(&self) -> f32 {
        let own = match &self.upload {
            Some(upload) => upload.share() * TEXTURE_SHARE,
            None => TEXTURE_SHARE + (1.0 - TEXTURE_SHARE) * self.stepped,
        };
        READING_SHARE + (1.0 - READING_SHARE) * own
    }

    /// Work for a frame's share of time. `true` once the level is ready to play.
    pub(super) fn frame(
        &mut self,
        renderer: &mut Renderer,
        vfs: Option<&dyn Vfs>,
        playing: &mut Playing,
        sound: &mut AppAudio,
        bodies: bool,
    ) -> Result<bool, String> {
        let began = Instant::now();
        self.frames += 1;
        while began.elapsed() < FRAME_BUDGET {
            let step = Instant::now();
            let done = self.done;
            let what = if std::mem::take(&mut self.again) {
                if !self.world_again(renderer, vfs, playing, bodies) {
                    return Ok(false);
                }
                "world"
            } else if let Some(upload) = self.upload.as_mut() {
                if upload.step(renderer, playing.session.scene(), &self.textures) {
                    "texture"
                } else {
                    self.finish_world(renderer, vfs, playing, bodies)?;
                    "world"
                }
            } else if let Some(key) = self.steps.front().map(|s| s.plan().map(|(key, _)| key)) {
                // T02-047: what a worker read for it is there, or the step reads for itself.
                let Some(prepared) = self.fetch(key.as_deref(), began) else {
                    return Ok(false);
                };
                let Some(next) = self.steps.pop_front() else {
                    continue;
                };
                self.done += 1;
                match (vfs, prepared) {
                    (Some(vfs), Some(prepared)) => {
                        let (what, used) =
                            prepared.scope(|| self.run(next, renderer, vfs, playing, sound));
                        self.ahead_stats.hits += used.hits;
                        self.ahead_stats.left += used.left;
                        what
                    }
                    (Some(vfs), None) => self.run(next, renderer, vfs, playing, sound),
                    (None, _) => "nothing",
                }
            } else {
                let since = *self.waiting.get_or_insert_with(Instant::now);
                if !sound.level_loaded(FRAME_BUDGET / 2, since.elapsed() >= SOUND_WAIT) {
                    return Ok(false);
                }
                tracing::info!(
                    ms = self.started.elapsed().as_millis(),
                    frames = self.frames,
                    steps = self.done,
                    longest_ms = self.longest.0.as_millis(),
                    longest = self.longest.1,
                    read_ahead_steps = self.ahead_stats.steps,
                    read_ahead_hits = self.ahead_stats.hits,
                    read_ahead_left = self.ahead_stats.left,
                    waited_ms = self.ahead_stats.waited.as_millis(),
                    "level entered in steps"
                );
                return Ok(true);
            };
            if self.done > done {
                self.stepped = stepped_on(self.stepped, &self.steps);
            }
            self.longest = self.longest.max((step.elapsed(), what));
        }
        Ok(false)
    }

    /// The textures are up: the rest of the world, and the list of what is to be read for play.
    fn finish_world(
        &mut self,
        renderer: &mut Renderer,
        vfs: Option<&dyn Vfs>,
        playing: &mut Playing,
        bodies: bool,
    ) -> Result<(), String> {
        let Some(upload) = self.upload.take() else {
            return Ok(());
        };
        let uploaded = upload_world(renderer, playing.session.scene(), upload)?;
        self.textures = Vec::new();
        tracing::info!(level = %playing.name, report = ?uploaded.report, "level on the GPU");
        // RFC 0013 amendment 18: the bloom bias the original's options hold.
        if let Some(vfs) = vfs {
            renderer.set_bloom_bias(crate::level_session::bloom_bias(vfs));
        }
        playing.uploaded = Some(renderer.world_generation());
        playing.world = Some(uploaded);
        playing.forget_uploads();
        let Some(vfs) = vfs else {
            return Ok(());
        };
        // T09-154: the models a level stores itself for its props (`dm_metropolis`).
        let in_world = playing.session.gameplay().in_world_prop_models();
        if !in_world.is_empty()
            && let Some(level) = ss2_vfs::levels::discover_levels(vfs)
                .ok()
                .and_then(|l| l.into_iter().find(|l| l.id == playing.level_id))
        {
            playing
                .item_cache
                .load_in_world(renderer, vfs, &level.wld, &in_world);
        }
        self.take_steps(renderer, vfs, playing, bodies);
        Ok(())
    }

    /// The level that is on the GPU begins again (T02-049). `false`: the renderer would not have it; the level is
    /// uploaded anew then, for its world is gone.
    fn world_again(
        &mut self,
        renderer: &mut Renderer,
        vfs: Option<&dyn Vfs>,
        playing: &mut Playing,
        bodies: bool,
    ) -> bool {
        let scene = playing.session.scene();
        let done = playing.world.as_mut().map(|world| {
            renderer.checked("beginning the level again", |renderer| {
                world.begin_again(renderer, scene)
            })
        });
        match done {
            Some(Ok(())) => {}
            Some(Err(e)) => {
                tracing::warn!("{} does not begin again, it is uploaded: {e}", playing.name);
                renderer.clear_world();
                return false;
            }
            None => {
                renderer.clear_world();
                return false;
            }
        }
        if let Some(vfs) = vfs {
            self.take_steps(renderer, vfs, playing, bodies);
        }
        true
    }

    /// The world is on the GPU: the steps are next.
    fn take_steps(
        &mut self,
        renderer: &Renderer,
        vfs: &dyn Vfs,
        playing: &mut Playing,
        bodies: bool,
    ) {
        // T02-047: listed at the start of the entry, so that the reading was under way during the upload.
        if self.listed.is_none() {
            self.list_steps(renderer, vfs, playing, bodies);
        }
        let listed = self.listed.take().unwrap_or_default();
        self.steps.extend(listed);
    }

    /// The steps that read what play will need, in the order they run in, and the reading of what they need under way
    /// on the worker threads (T02-047): nothing in the list depends on the upload, so it is made when the entry begins
    /// and the upload and the HUD's pictures are no longer time in which the workers are idle.
    fn list_steps(
        &mut self,
        renderer: &Renderer,
        vfs: &dyn Vfs,
        playing: &mut Playing,
        bodies: bool,
    ) {
        // T09-282: what can fly is read now, not in the frame it appears.
        let gameplay = playing.session.gameplay();
        let flying = gameplay.flying_models();
        let kinds = gameplay.puppet_kinds();
        let mut steps = VecDeque::new();
        let sources = playing.projectile_models.sources(renderer, vfs);
        steps.extend(sources.into_iter().map(|source| {
            let file = playing.projectile_models.file_of(vfs, source);
            Step::Projectile(source, file.unwrap_or_default())
        }));
        steps.extend(flying.pieces.iter().cloned().map(Step::Piece));
        steps.extend(flying.breaking.iter().cloned().map(Step::Breaking));
        steps.extend(kinds.iter().map(|(p, _)| Step::BreakingKind(p.clone())));
        let mut hit = gameplay.surface_models();
        hit.extend(flying.substitutes.iter().cloned());
        steps.extend(hit.into_iter().map(Step::Surface));
        steps.extend(flying.items.iter().cloned().map(Step::Item));
        steps.push_back(Step::Pipeline);
        // The models the placed items and props show, and a broken prop's next phase.
        steps.extend(
            crate::item_render::warm_paths(gameplay, &(&flying.substitutes | &flying.props))
                .into_iter()
                .map(Step::Item),
        );
        let hinged = crate::item_render::hinged_models(gameplay).into_iter();
        steps.extend(hinged.map(|(model, bone)| Step::Hinged(model, bone)));
        // T03-047: and what a spawner or a weapon switch would read in play.
        // T03-098: and the bodies of the characters the players chose.
        let looks = level_preload::look_models(vfs, &playing.session);
        steps.extend(
            level_preload::steps(gameplay, playing.weapons.as_ref(), bodies, &looks)
                .into_iter()
                .map(Step::Play),
        );
        // T03-046: last, for the steps above read effects too.
        steps.push_back(Step::Pictures);
        // T02-049: what the game before in this level had read is there.
        steps.retain(|step| !self.read.steps.contains(step));
        self.read_ahead(steps.iter());
        self.listed = Some(steps);
    }

    /// Ask the worker threads to read for `steps`, after those asked for before (starting them the first time).
    fn read_ahead<'a>(&mut self, steps: impl Iterator<Item = &'a Step>) {
        if self.ahead.is_none()
            && let Some(shared) = &self.shared
        {
            self.ahead = LoadAhead::start(Arc::clone(shared), load_ahead::worker_count());
        }
        let Some(ahead) = &self.ahead else {
            return;
        };
        for (key, plan) in steps.filter_map(Step::plan) {
            ahead.submit(key, plan);
        }
    }

    /// What the workers read for the step `key` (the one at the front of the queue), waiting for them at most what is
    /// left of the frame that began at `began`. `None`: it is not ready yet, the frame ends; `Some(None)`: the step reads
    /// for itself, as it always did.
    fn fetch(&mut self, key: Option<&str>, began: Instant) -> Option<Option<Prepared>> {
        let (Some(ahead), Some(key)) = (&self.ahead, key) else {
            return Some(None);
        };
        let asked = Instant::now();
        let taken = ahead.take(key, FRAME_BUDGET.saturating_sub(began.elapsed()));
        self.ahead_stats.waited += asked.elapsed();
        match taken {
            Take::Ready(prepared) => {
                self.pending_since = None;
                self.ahead_stats.steps += 1;
                Some(Some(prepared))
            }
            Take::Nothing => {
                self.pending_since = None;
                Some(None)
            }
            Take::Pending => {
                let since = *self.pending_since.get_or_insert_with(Instant::now);
                if since.elapsed() < STALL {
                    return None;
                }
                // A worker that does not answer must not hold the level: the step reads for itself.
                tracing::warn!(
                    step = key,
                    "a read-ahead took too long; the step reads for itself"
                );
                ahead.abandon(key);
                self.pending_since = None;
                Some(None)
            }
        }
    }

    fn run(
        &mut self,
        step: Step,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        playing: &mut Playing,
        sound: &mut AppAudio,
    ) -> &'static str {
        if step.fills_a_cache() {
            self.read.steps.insert(step.clone());
        }
        match step {
            Step::Projectile(source, _) => {
                if let Some(model) = playing.projectile_models.load(renderer, vfs, source) {
                    self.breaks(&model, vfs, playing, sound);
                }
                "projectile"
            }
            Step::Pictures => {
                if let Some(particles) = playing.particles.as_mut() {
                    let missing = particles.missing_pictures(renderer);
                    tracing::info!(pictures = missing.len(), "the effects' pictures to read");
                    self.steps.extend(missing.into_iter().map(Step::Picture));
                }
                "effects"
            }
            Step::Picture(path) => {
                if let Some(particles) = playing.particles.as_mut() {
                    particles.load_picture(renderer, vfs, &path);
                }
                "effect picture"
            }
            Step::Breaking(model) => {
                self.breaks(&model, vfs, playing, sound);
                "destruction"
            }
            Step::BreakingKind(params) => {
                sound.prepare_kind(&mut playing.sounds, vfs, &params);
                if let Some(model) = playing.debris.model_of(vfs, &params) {
                    self.breaks(&model, vfs, playing, sound);
                }
                "destruction"
            }
            Step::Piece(model) => {
                playing.debris.load_piece(renderer, vfs, &model);
                // A piece that flew off a character is no piece of a model that broke: its sound is asked for here (T09-911).
                sound.prepare_piece(&mut playing.sounds, vfs, &model);
                // A piece breaks in its turn as it lands (T09-201).
                self.breaks(&model, vfs, playing, sound);
                "piece"
            }
            Step::Surface(model) => {
                let material = plans::surface_of(vfs, &model);
                let of = material.as_deref();
                sound.prepare_surface(&mut playing.sounds, vfs, &model, of);
                if let Some(particles) = playing.particles.as_mut() {
                    particles.prepare_surface(vfs, &model, material);
                }
                "surface"
            }
            Step::Item(model) => {
                playing.item_cache.load(renderer, vfs, &model);
                "item"
            }
            Step::Hinged(model, bone) => {
                playing.item_cache.load_parted(renderer, vfs, &model, &bone);
                "item"
            }
            Step::Pipeline => {
                if renderer.checked("building the pipelines", |r| r.prepare_pipelines()) {
                    self.steps.push_front(Step::Pipeline);
                }
                "pipeline"
            }
            Step::Play(step) => {
                step.run(
                    renderer,
                    vfs,
                    &mut playing.puppet_cache,
                    &mut playing.weapon_cache,
                    &mut playing.viewmodels,
                );
                step.name()
            }
        }
    }
}

impl Entry {
    /// Read what the model at `model` plays and throws as it breaks (T03-099): its file is opened once for all of it,
    /// and in play not at all. The models of its pieces become steps.
    fn breaks(&mut self, model: &str, vfs: &dyn Vfs, playing: &mut Playing, sound: &mut AppAudio) {
        if !self.read.broken.insert(model.to_ascii_lowercase()) {
            return;
        }
        let config =
            crate::load_ahead::memo("destruction", &crate::load_ahead::key_of(model), || {
                destruction_of(vfs, model)
            });
        if let Some(particles) = playing.particles.as_mut() {
            particles.prepare_break(vfs, model, config.as_ref());
        }
        sound.prepare_break(&mut playing.sounds, vfs, model, config.as_ref());
        let pieces = playing.debris.prepare_break(model, config);
        for piece in &pieces {
            sound.prepare_piece(&mut playing.sounds, vfs, piece);
        }
        let pieces: Vec<Step> = pieces.into_iter().map(Step::Piece).collect();
        if !pieces.is_empty() {
            self.read_ahead(pieces.iter());
            add_before_pictures(&mut self.steps, pieces);
        }
    }
}

/// Add `more` to `steps`, and look for the effects' pictures after them (T03-109): a piece breaks into effects of its
/// own, whose pictures were read in play when they were looked for before it.
fn add_before_pictures(steps: &mut VecDeque<Step>, more: Vec<Step>) {
    steps.retain(|step| *step != Step::Pictures);
    steps.extend(more);
    steps.push_back(Step::Pictures);
}

impl Playing {
    /// The renderer's world is a new one: every handle the caches hold belongs to the old one, so everything drawn is
    /// resolved and drawn again (T09-040, T09-061, T07-055).
    fn forget_uploads(&mut self) {
        self.puppet_cache = PuppetModelCache::new();
        self.puppet_draws = PuppetDraws::default();
        self.puppet_alive_at_build = None;
        self.item_cache = ItemModelCache::new();
        self.item_batches = Arc::default();
        self.item_draws = ItemDraws::default();
        self.item_count_at_build = None;
        self.door_cache = DoorModelCache::new();
        self.door_batches = Vec::new();
        self.door_draws = DoorDraws::default();
        self.door_built = false;
        self.script_draw.reset();
        self.pose_memo.clear();
        self.viewmodels = ViewModelCache::default();
    }
}

impl super::App {
    /// Whether a level is being entered: the world stands and the loading screen is up.
    pub(super) fn entering(&self) -> bool {
        matches!(&self.phase, Some(super::Phase::Playing(p)) if p.entry.is_some())
    }

    /// The input of the loading screen: moving its text, and the key a loaded level waits for. `true` when it was
    /// taken.
    pub(super) fn start_event(&mut self, event: &PlatformEvent) -> bool {
        let PlatformEvent::Input(input) = event else {
            return false;
        };
        // T09-855: under a menu the press is the menu's, whatever waits behind it.
        if self.state.scene != Scene::Playing && is_press(input) {
            return false;
        }
        // A release still ends what was held on the screen before the menu came.
        let loading = matches!(self.phase, Some(super::Phase::Loading(_)));
        // T03-146: a finger is a press when it lifts in its place, and a drag along the description scrolls it.
        let mut tapped = false;
        if loading || self.entering() {
            let at = match *input {
                InputEvent::Touch { x, y, .. } => Vec2 { x, y },
                _ => self.cursor,
            };
            let at = self.canvas().map(|canvas| canvas.to_canvas(at));
            if self.loading_screen.scroll_event(input, at) {
                return true;
            }
            if let InputEvent::Touch { id, phase, x, y } = *input {
                let slop = self.touch_slop() / self.canvas().map_or(1.0, |canvas| canvas.scale);
                match self
                    .loading_screen
                    .finger(id, phase, at.unwrap_or(Vec2 { x, y }), slop)
                {
                    FingerAnswer::Ignored => {}
                    FingerAnswer::Taken => return true,
                    FingerAnswer::Tap => tapped = true,
                }
            }
        }
        if tapped {
            // Only a level that asks for it is started by a tap; one that still loads takes it and does nothing.
            if self.start_key != StartKey::Asked || !self.entering() {
                return true;
            }
        } else if self.start_key != StartKey::Asked || !self.entering() || !is_press(input) {
            return false;
        }
        self.start_key = StartKey::Off;
        self.capture_cursor(true);
        // What is held was pressed for the screen, not for the game.
        self.controls.release_all();
        self.play_entry_movies();
        true
    }

    /// Let go of every finger and key when input was answered without being looked at
    /// ([`ss2_platform::system_ui::answer_input`]): the end of a press may have been in it.
    pub(super) fn forget_dropped_input(&mut self) {
        if ss2_platform::system_ui::take_dropped_input() {
            self.controls.release_all();
            self.release_touch();
            self.release_play_touch();
        }
    }

    /// The frame's part of putting the level on the GPU. `true` while there is more to do: the loading screen is this
    /// frame's picture then.
    pub(super) fn enter_step(&mut self, visible: Option<Rect>) -> Result<bool, String> {
        let (Some(renderer), Some(super::Phase::Playing(playing))) =
            (self.renderer.as_mut(), self.phase.as_mut())
        else {
            return Ok(false);
        };
        let vfs = self.levels.vfs();
        let fresh = playing.uploaded != Some(renderer.world_generation());
        let again = std::mem::take(&mut playing.again);
        let mut entry = match playing.entry.take() {
            Some(entry) if entry.belongs_to(renderer) => entry,
            old if fresh => {
                // T02-021: the first upload takes the level's textures, which are dropped once on the GPU; a later
                // one (the device was rebuilt) reads them again.
                let again = playing.uploaded.is_some() || old.is_some();
                let mut textures = std::mem::take(&mut playing.textures);
                if textures.is_empty() {
                    textures = old.map(Entry::into_textures).unwrap_or_default();
                }
                if textures.is_empty() && again {
                    textures = self.levels.reload_textures(&playing.level_id);
                }
                // The original's anti-aliasing option, before the level (a change of the count drops the world).
                if let Some(vfs) = vfs {
                    crate::level_session::apply_anti_aliasing(
                        renderer,
                        vfs,
                        self.game.video.anti_aliasing,
                    );
                }
                playing.anti_aliasing = self.game.video.anti_aliasing;
                // T04-157: a card with little memory of its own gets the textures it has room for.
                if let Some(room) = renderer.fit_textures_to_card() {
                    tracing::info!(room_mib = room >> 20, "room for the level's textures");
                }
                let shared = self.levels.shared_vfs();
                // T04-001b: a GPU out-of-memory or validation error of the upload is caught and said in the log.
                renderer
                    .checked("loading the level", |renderer| {
                        Entry::start(renderer, playing, textures, shared)
                    })
                    .map_err(|e| format!("cannot upload {}: {e}", playing.name))?
            }
            _ if again => Entry::start_again(
                renderer,
                std::mem::take(&mut playing.read),
                self.levels.shared_vfs(),
            ),
            _ => return Ok(false),
        };
        // T03-046: the view key shows his own body at any time, and each weapon he then took up held a frame for 40 to
        // 100 ms. A phone keeps its memory: there only a body that is seen from the start is read.
        let bodies = !cfg!(target_os = "android")
            || self.coop.is_some()
            || playing.session.renders_in_third_person();
        let asked = self.start_key == StartKey::Asked && entry.finished();
        let turn = Turn::of(entry.turns);
        entry.turns = entry.turns.saturating_add(1);
        // T02-047: the reading for the steps to come begins now.
        if turn == Turn::Made
            && let Some(vfs) = vfs
        {
            entry.list_steps(renderer, vfs, playing, bodies);
        }
        // T03-046: the HUD's pictures are read here, not in the first picture that shows them.
        if turn == Turn::Hud
            && let Some(vfs) = vfs
        {
            self.hud.preload(renderer, vfs);
        }
        if turn == Turn::Work
            && !asked
            && entry
                .frame(renderer, vfs, playing, &mut self.sound, bodies)
                .map_err(|e| format!("cannot upload {}: {e}", playing.name))?
        {
            if self.start_key == StartKey::Off {
                playing.read = entry.read;
                self.covered = COVERED_FRAMES;
                self.forget_dropped_input();
                // T09-855: what was moved and pressed at the loading screen does not act in the level.
                self.controls.forget_presses();
                return Ok(false);
            }
            self.start_key = StartKey::Asked;
        }
        let asks = self.start_key == StartKey::Asked && entry.finished();
        self.loading_screen
            .prepare(renderer, &self.levels, &playing.level_id);
        self.loading_screen.build(
            &playing.name,
            entry.displayed(),
            asks,
            &self.menu_view,
            visible,
            self.hud.strings(),
        );
        // T03-098: a character a player takes after this is read by a thread, not in a frame of play.
        if let Some(shared) = self.levels.shared_vfs() {
            playing.puppet_cache.read_in_background(shared.clone());
            // T03-109: nor is a weapon he is given that the level does not have.
            playing.late_steps = LateSteps::new(shared, bodies);
        }
        playing.entry = Some(entry);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T10-212: the bar went from nearly full back to four fifths when the effects' pictures were looked for, and a little
    /// with everything that was found to break.
    #[test]
    fn the_bar_never_goes_back_when_more_steps_come_to_light() {
        let piece = |i: usize| Step::Piece(format!("{i}.mdl"));
        let mut steps: VecDeque<Step> = (0..30).map(piece).collect();
        steps.push_back(Step::Pictures);
        let (mut bar, mut done) = (0.0, 0);
        while let Some(step) = steps.pop_front() {
            done += 1;
            if done == 10 {
                add_before_pictures(&mut steps, (30..50).map(piece).collect());
            }
            if step == Step::Pictures {
                steps.extend((0..100).map(|i| Step::Picture(format!("{i}.tex"))));
            }
            let next = stepped_on(bar, &steps);
            assert!(next > bar && next <= 1.0, "{done}: {bar} to {next}");
            bar = next;
        }
        assert_eq!(done, 151);
        assert!((bar - 1.0).abs() < 1e-4, "{bar}");
        // Steps that are all known at the start fill it evenly.
        let even = stepped_on(0.0, &(0..3).map(piece).collect());
        assert!((even - 0.25).abs() < 1e-6, "{even}");
    }

    /// T03-109: smoke, teeth and splinters of a piece were read from the archives in the frame it first broke, for the
    /// pictures had been looked for before the piece was read.
    #[test]
    fn pictures_are_looked_for_after_the_last_thing_that_can_break() {
        let mut steps: VecDeque<Step> = [Step::Pipeline, Step::Pictures].into();
        add_before_pictures(&mut steps, vec![Step::Piece("tooth.mdl".into())]);
        // The piece breaks into another one, once the pictures are the only step left.
        steps.drain(..2);
        add_before_pictures(&mut steps, vec![Step::Piece("splinter.mdl".into())]);
        let left: Vec<Step> = steps.into();
        assert!(left == [Step::Piece("splinter.mdl".into()), Step::Pictures]);
    }
}
