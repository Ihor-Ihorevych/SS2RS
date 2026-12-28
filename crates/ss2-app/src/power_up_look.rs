//! What the power-ups look like, drawn (T04-164; what they look like is [`ss2_game::power_up_looks`]).
//!
//! The materials of all of them are read as a level is entered and kept with the models of its characters
//! ([`crate::puppet_render::PuppetModelCache`]). A look is laid on by changing the passes of what is drawn: a material
//! worn instead of the wearer's own takes the place of its surface ([`PassLook::replaces_base`]), any other follows the
//! passes that are there. The weapons in the player's own view and in the hands of a body are dressed as they are drawn,
//! every frame; a body is built with its look, and built anew as that changes ([`tell_bodies`]).
//!
//! **Chosen here**: the particle effects play for the players whose bodies are seen, the others of a co-op game and
//! one's own behind the view; not around the eyes of a player who looks out of them.

use std::collections::BTreeMap;

use ss2_core::math::Mat4;
use ss2_game::coop::PlayerSlot;
use ss2_game::items::PowerUpIndex;
use ss2_game::play::PlaySession;
use ss2_game::power_up_looks::{self, PowerUpLook, Worn};
use ss2_particles::{EffectHandle, ParticleSystem};
use ss2_render::{PassLook, Renderer, SkinnedDraw, TextureHandle};
use ss2_render_api::scene_data::{MaterialData, TextureData};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, StandaloneMaterial, load_standalone_material};

use crate::level_session::pass_looks;
use crate::load_ahead::memo;
use crate::muzzle::owner_of;
use crate::particles_view::{EffectFiles, load_file};
use crate::puppet_render::PlayerBody;

/// The name what a plan read is set aside under.
pub(crate) const LOOKS: &str = "power-up looks";

/// The looks and their materials as they are in the files.
pub(crate) struct ReadLooks {
    looks: Vec<PowerUpLook>,
    /// The material of each look.
    materials: Vec<Option<StandaloneMaterial>>,
}

/// Read all of it. A look whose material cannot be read is worn without one, so that nobody is drawn as nothing.
pub(crate) fn read_looks(vfs: &dyn Vfs) -> ReadLooks {
    let mut looks = power_up_looks::read_or_none(vfs);
    let materials = looks
        .iter_mut()
        .map(|look| {
            let path = &look.material.as_ref()?.path;
            let read = VfsPath::new(path)
                .map_err(|e| e.to_string())
                .and_then(|path| {
                    load_standalone_material(vfs, &path, &LoadOptions::default())
                        .map_err(|e| e.to_string())
                });
            match read {
                Ok(material) => Some(material),
                Err(e) => {
                    tracing::warn!(power_up = ?look.power_up, error = %e, "a power-up's material not read");
                    look.material = None;
                    None
                }
            }
        })
        .collect();
    ReadLooks { looks, materials }
}

/// A material on the GPU, as it is drawn over another one and in place of it.
#[derive(Default)]
struct Layer {
    over: Vec<PassLook>,
    instead: Vec<PassLook>,
}

/// The looks of the power-ups, on the GPU.
#[derive(Default)]
pub(crate) struct PowerUpLooks {
    looks: Vec<PowerUpLook>,
    layers: Vec<Layer>,
}

impl PowerUpLooks {
    /// Read them, or take what a plan read of them, and put them on the GPU.
    pub(crate) fn load(renderer: &mut Renderer, vfs: &dyn Vfs) -> Self {
        let ReadLooks { looks, materials } = memo(LOOKS, "", || read_looks(vfs));
        let layers = materials
            .into_iter()
            .map(|material| material.map_or_else(Layer::default, |m| upload(renderer, &m)))
            .collect();
        Self { looks, layers }
    }

    /// What a player with the `active` power-ups wears.
    pub(crate) fn worn(&self, active: &[PowerUpIndex]) -> Worn {
        power_up_looks::worn(&self.looks, active)
    }

    /// Whether a player with them has a shadow.
    pub(crate) fn casts_shadow(&self, active: &[PowerUpIndex]) -> bool {
        power_up_looks::casts_shadow(&self.looks, active)
    }

    /// The particle effects of the `active` ones.
    pub(crate) fn effects<'a>(
        &'a self,
        active: &'a [PowerUpIndex],
    ) -> impl Iterator<Item = (PowerUpIndex, &'a str)> {
        let shown = self.looks.iter().filter(|l| active.contains(&l.power_up));
        shown.filter_map(|look| Some((look.power_up, look.effect.as_deref()?)))
    }

    /// Lay `worn` on something drawn with `passes`.
    pub(crate) fn dress(&self, worn: &Worn, passes: &mut Vec<PassLook>) {
        let mut layers = worn.layers.iter().filter_map(|&i| self.layers.get(i));
        if worn.instead
            && let Some(first) = layers.next()
        {
            passes.clone_from(&first.instead);
        }
        for layer in layers {
            passes.extend(layer.over.iter().cloned());
        }
    }

    /// [`Self::dress`] for draws of a model with bones.
    pub(crate) fn dress_draws(&self, worn: &Worn, draws: &mut [SkinnedDraw]) {
        if worn.is_nothing() {
            return;
        }
        for draw in draws {
            self.dress(worn, &mut draw.passes);
            if worn.instead {
                // What was glass is of the new material now.
                draw.refraction = None;
            }
        }
    }
}

/// The passes of `read`, its textures on the GPU.
fn upload(renderer: &mut Renderer, read: &StandaloneMaterial) -> Layer {
    for line in &read.skipped {
        tracing::debug!("a power-up's material, skipped: {line}");
    }
    let textures: Vec<Option<TextureHandle>> = read
        .textures
        .iter()
        .map(|t| upload_texture(renderer, t))
        .collect();
    let texture = |i: u32| textures.get(i as usize).copied().flatten();
    // Drawn on the first coordinates of whoever wears it.
    let instead = pass_looks(&read.material, false, texture);
    let over = pass_looks(&laid_over(&read.material), false, texture);
    Layer { over, instead }
}

fn upload_texture(renderer: &mut Renderer, data: &TextureData) -> Option<TextureHandle> {
    if !renderer.supports(data.format) {
        return None;
    }
    renderer
        .create_texture(data)
        .inspect_err(|e| tracing::warn!(error = %e, "a power-up's texture not uploaded"))
        .ok()
}

/// `material` with its first config drawn over what is there, like the others.
fn laid_over(material: &MaterialData) -> MaterialData {
    let mut over = material.clone();
    for pass in &mut over.passes {
        pass.replaces_base = false;
    }
    over
}

/// Tell the bodies which power-ups their players have now: the local player's `own`, which only shows them while it is
/// seen, and those of the `others`. Whether one of them is to be built anew.
pub(crate) fn tell_bodies(
    looks: &PowerUpLooks,
    session: &mut PlaySession,
    own: &mut PlayerBody,
    others: &mut BTreeMap<PlayerSlot, PlayerBody>,
) -> bool {
    let mine = if session.shows_own_body() {
        active(session)
    } else {
        Vec::new()
    };
    let mut changed = own.has_power_ups(looks, mine);
    for (seat, body) in others {
        let theirs = session.as_seat(*seat, |s| active(s)).unwrap_or_default();
        changed |= body.has_power_ups(looks, theirs);
    }
    changed
}

/// The power-ups of the player of `session`.
pub(crate) fn active(session: &PlaySession) -> Vec<PowerUpIndex> {
    let active = session.active_power_ups();
    active.into_iter().map(|(power_up, _)| power_up).collect()
}

/// A particle effect a power-up plays this frame.
pub(crate) struct Sparks<'a> {
    pub(crate) seat: PlayerSlot,
    pub(crate) power_up: PowerUpIndex,
    /// The `.pfx` file.
    pub(crate) effect: &'a str,
    /// Where the player's body is.
    pub(crate) at: Mat4,
}

/// What the power-ups of the players with these `bodies` play, those that are drawn.
pub(crate) fn sparks<'a>(
    looks: &'a PowerUpLooks,
    bodies: impl Iterator<Item = (PlayerSlot, &'a PlayerBody)>,
) -> Vec<Sparks<'a>> {
    let mut out = Vec::new();
    for (seat, body) in bodies {
        let Some((active, at)) = body.seen_power_ups() else {
            continue;
        };
        out.extend(looks.effects(active).map(|(power_up, effect)| Sparks {
            seat,
            power_up,
            effect,
            at,
        }));
    }
    out
}

/// The particle effects that play for the power-ups of the players.
#[derive(Default)]
pub(crate) struct PowerUpEffects {
    playing: BTreeMap<(PlayerSlot, PowerUpIndex), EffectHandle>,
    seed: u64,
}

impl PowerUpEffects {
    /// Start those of `wanted` that do not play, move those that do, and let the others die out.
    pub(crate) fn follow(
        &mut self,
        wanted: &[Sparks<'_>],
        system: &mut ParticleSystem,
        files: &mut EffectFiles,
        vfs: &dyn Vfs,
    ) {
        self.playing.retain(|key, handle| {
            let goes_on = wanted.iter().any(|s| (s.seat, s.power_up) == *key);
            if !goes_on {
                system.terminate(*handle);
            }
            goes_on
        });
        for sparks in wanted {
            let Some(owner) = owner_of(sparks.at) else {
                continue;
            };
            let key = (sparks.seat, sparks.power_up);
            if let Some(handle) = self.playing.get(&key) {
                system.set_owner(*handle, owner);
            } else if let Some(effect) = load_file(files, vfs, sparks.effect) {
                self.seed += 1;
                let handle = system.spawn(effect, owner, 1.0, self.seed, true, false);
                self.playing.insert(key, handle);
            }
        }
    }
}

#[cfg(test)]
#[path = "power_up_look_tests.rs"]
mod tests;
