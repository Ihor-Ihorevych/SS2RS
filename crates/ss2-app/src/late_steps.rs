//! What the loading screen could not foresee, read in play without holding a frame (T03-109). A level names every weapon
//! that lies in it, is made in it or is given by its chapters, and those are read before it is played
//! ([`crate::level_preload`]). The console's `give`, a map of one's own or a co-op partner's gift can still hand the
//! player another, and the first look at it held the frame for a tenth of a second: its model was read, unpacked and
//! sent to the graphics card in the frame it was taken out.
//!
//! So as soon as he *has* a weapon that is not read, its files are read by the threads that read ahead for the loading
//! screen ([`crate::load_ahead`]). A frame sends about [`FRAME_BYTES`] of their pictures to the graphics card (a weapon
//! has up to 17 MB of them, 30 ms in one frame), and the one after the last makes the model of them. Taking a weapon out
//! takes longer than that; if it does not, his hands stay empty for the frames that are missing ([`LateSteps::coming`]).

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ss2_game::bomb_glare::SeriousBombGlare;
use ss2_game::sniper_zoom::{SniperZoom, ZoomParams, load_zoom_params};
use ss2_game::weapon_data::{WeaponDataCache, player_weapon_indices};
use ss2_game::weapon_switch::OwnedWeapons;
use ss2_render::Renderer;
use ss2_render_api::scene_data::TextureData;
use ss2_vfs::{DirEntry, ReadSeek, Stat, Vfs, VfsPath};

use crate::level_preload::PlayStep;
use crate::load_ahead::{LoadAhead, Take, taken};
use crate::load_ahead_plans::play_plan;
use crate::puppet_render::PuppetModelCache;
use crate::viewmodel::ViewModelCache;

/// The threads that read in play: the game needs the others.
const WORKERS: usize = 2;

/// A frame sends no further picture once it has sent this many bytes: a millisecond or two.
const FRAME_BYTES: usize = 1024 * 1024;

/// A file up to this many bytes that a plan has read is there for its step to read again: which tool a hand holds and
/// where it sits is asked by both. The large ones are models and pictures, and those the step finds made.
const SMALL: usize = 256 * 1024;

/// The small files a plan read, by their path.
type Files = BTreeMap<String, Vec<u8>>;

/// The name they are set aside under by a plan.
const FILES: &str = "files";

/// The files under it, those of [`Files`] without going to the archives; what is read otherwise is added to them.
struct Kept<'a> {
    under: &'a dyn Vfs,
    files: Mutex<Files>,
}

impl<'a> Kept<'a> {
    fn new(under: &'a dyn Vfs, files: Files) -> Self {
        Self {
            under,
            files: Mutex::new(files),
        }
    }

    fn into_files(self) -> Files {
        self.files
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Vfs for Kept<'_> {
    fn stat(&self, path: &VfsPath) -> ss2_core::Result<Stat> {
        self.under.stat(path)
    }

    fn open(&self, path: &VfsPath) -> ss2_core::Result<Box<dyn ReadSeek>> {
        self.under.open(path)
    }

    fn list(&self, dir: &VfsPath) -> ss2_core::Result<Vec<DirEntry>> {
        self.under.list(dir)
    }

    fn read(&self, path: &VfsPath) -> ss2_core::Result<Vec<u8>> {
        let files = || self.files.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(bytes) = files().get(path.as_str()) {
            return Ok(bytes.clone());
        }
        let bytes = self.under.read(path)?;
        if bytes.len() <= SMALL {
            files().insert(path.as_str().to_owned(), bytes.clone());
        }
        Ok(bytes)
    }
}

/// Numbers that play asks the game's files for once, read as the level is entered: the frame of the first zoom and of the
/// bomb used to.
#[derive(Default)]
pub(crate) struct Numbers {
    zoom: Option<ZoomParams>,
    glare: Option<SeriousBombGlare>,
}

impl Numbers {
    pub(crate) fn read(vfs: &dyn Vfs) -> Self {
        Self {
            zoom: load_zoom_params(vfs, false).ok(),
            glare: Some(SeriousBombGlare::read_or_retail(vfs)),
        }
    }

    /// The sniper's zoom, not zoomed.
    pub(crate) fn zoom(&self) -> Option<SniperZoom> {
        self.zoom.map(SniperZoom::new)
    }

    /// The Serious Bomb's white-out.
    pub(crate) fn glare(&self) -> SeriousBombGlare {
        self.glare.clone().unwrap_or_else(SeriousBombGlare::retail)
    }
}

/// The steps that are read in play, in the order they were asked for.
#[derive(Default)]
pub(crate) struct LateSteps {
    /// Where to read from; without it nothing is read ahead, and whoever needs a thing reads it himself.
    vfs: Option<Arc<dyn Vfs>>,
    /// The threads, while there is something to read.
    ahead: Option<LoadAhead>,
    waiting: VecDeque<PlayStep>,
    /// What the thread made for the first of them, and how many of its pictures are sent.
    sending: Option<(Take, usize)>,
    /// Players are seen from outside: how a body holds a weapon is wanted too.
    bodies: bool,
    /// What the player had when it was last looked at.
    seen: OwnedWeapons,
}

impl LateSteps {
    /// Read from `vfs`, on threads; with `bodies` how a body seen from outside holds a weapon too.
    pub(crate) fn new(vfs: Arc<dyn Vfs>, bodies: bool) -> Self {
        Self {
            vfs: Some(vfs),
            bodies,
            ..Self::default()
        }
    }

    /// The player has `owned`: what `views` does not know of it is to be read.
    pub(crate) fn ask(&mut self, owned: OwnedWeapons, views: &ViewModelCache) {
        if owned == self.seen {
            return;
        }
        self.seen = owned;
        let Some(vfs) = &self.vfs else { return };
        let new = player_weapon_indices().filter(|i| owned.contains(*i) && !views.knows(*i));
        let new: Vec<u16> = new.filter(|i| !self.coming(*i)).collect();
        // The hands first: they are what he looks at.
        let steps = new.iter().map(|i| PlayStep::Weapon(*i));
        let held = new
            .iter()
            .filter(|_| self.bodies)
            .map(|i| PlayStep::Held(*i));
        for step in steps.chain(held) {
            if self.ahead.is_none() {
                self.ahead = LoadAhead::start(Arc::clone(vfs), WORKERS);
            }
            let (Some(ahead), Some((key, plan))) = (&self.ahead, play_plan(&step)) else {
                return;
            };
            ahead.submit(
                key,
                Box::new(move |vfs, out| {
                    let kept = Kept::new(vfs, Files::new());
                    plan(&kept, out);
                    out.put(FILES, "", kept.into_files());
                }),
            );
            self.waiting.push_back(step);
        }
    }

    /// Whether weapon `index` is being read: it is not to be drawn yet.
    pub(crate) fn coming(&self, index: u16) -> bool {
        self.waiting.contains(&PlayStep::Weapon(index))
    }

    /// Whether the model of weapon `index` in a body's hand is being read: it is not to be held yet.
    pub(crate) fn coming_in_hand(&self, index: u16) -> bool {
        self.waiting.contains(&PlayStep::Held(index))
    }

    /// Upload some of the next thing that is read, if there is one: a few pictures, or what is made of them.
    pub(crate) fn step(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        puppets: &mut PuppetModelCache,
        weapons: &mut WeaponDataCache,
        views: &mut ViewModelCache,
    ) {
        let (Some(ahead), Some(step)) = (&self.ahead, self.waiting.front()) else {
            return;
        };
        let Some((key, _)) = play_plan(step) else {
            self.waiting.pop_front();
            return;
        };
        if self.sending.is_none() && !ahead.done(&key) {
            return;
        }
        let taken_now = || (ahead.take(&key, Duration::ZERO), 0);
        let (made, sent) = self.sending.get_or_insert_with(taken_now);
        if let Take::Ready(prepared) = made
            && send_pictures(renderer, &prepared.pictures(), sent)
        {
            return;
        }
        let (Some((made, _)), Some(step)) = (self.sending.take(), self.waiting.pop_front()) else {
            return;
        };
        let mut run = || {
            let files = taken::<Files>(FILES, "").unwrap_or_default();
            step.run(renderer, &Kept::new(vfs, files), puppets, weapons, views);
        };
        match made {
            Take::Ready(prepared) => {
                prepared.scope(run);
            }
            // A thread could not read it: it is read here, and says what is wrong with it.
            Take::Nothing | Take::Pending => run(),
        }
        if self.waiting.is_empty() {
            // The threads end.
            self.ahead = None;
        }
    }
}

/// Send about [`FRAME_BYTES`] of `pictures` from the one at `sent` on; whether there was one to send. The step that uses
/// them finds them on the graphics card ([`Renderer::create_texture`]).
fn send_pictures(renderer: &mut Renderer, pictures: &[&TextureData], sent: &mut usize) -> bool {
    let mut bytes = 0;
    let before = *sent;
    while bytes < FRAME_BYTES
        && let Some(picture) = pictures.get(*sent)
    {
        *sent += 1;
        bytes += picture.mips.iter().map(Vec::len).sum::<usize>();
        if renderer.supports(picture.format)
            && let Err(e) = renderer.create_texture(picture)
        {
            tracing::warn!(error = %e, "a picture was not sent ahead");
        }
    }
    *sent > before
}

#[cfg(test)]
#[path = "late_steps_tests.rs"]
mod tests;
