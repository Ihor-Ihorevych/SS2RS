//! What a shot shows at the weapon's muzzle (roadmap T04-050): the flare of the view model's `Muzzle` slot and the
//! particle effects its `Fire` animation asks for, both in the viewmodel pass's own camera space; and the spent
//! casings it throws (T04-051), which leave that space for the world.
//!
//! **The original's rule** (read in the decompiled game module and the data). The shot starts the weapon model's
//! `Fire` animation, whose events do the rest:
//!
//! * `CRenderMuzzleFlashAnimEvent` names a slot of the model (an attachment child, hidden, filled with a flare
//!   model such as `Flare02.mdl`): the game shows a copy of it, turned by a random angle about its own length, and
//!   takes it away at the weapon's next step (`OnAnimEventRenderMuzzleFlash`, `HideMuzzleFlash`). A step is one
//!   frame (`main-loop.md`), so a flash is seen for **one frame**.
//! * `CSamEffectAnimEvent` plays an event of the model's own particle scheme at a slot, attached to it
//!   (`CPlayerWeaponEffectForOneHandAnimEvent` the same for one hand only, T09-037).
//!
//! **Casings** are particle effects of the same events: an emitter drawing from the game's casing pictures
//! (`Textures/Effects/Bullets/`), one sprite a shot, falling and turning as its own data says. The minigun has a
//! file of its own for them (the scheme event `Bullets`, at its `Bullets` slot); the Uzi's are an emitter of its
//! fire effects, beside the smoke. Those emitters are taken out of the view's effect and run in **world space**:
//! they fall by the world's gravity and stay behind a player who runs on. They are **drawn in the viewmodel pass**,
//! mapped to the pixel they have in the world ([`Sight`]): they leave the gun on its own side, where the pass would
//! otherwise paint the gun over them (the price: no wall hides a casing).
//!
//! The flare's mesh, texture, colour and blend (additive for both retail flares) are read from its model. It is
//! drawn as triangles of the viewmodel pass's particle layer
//! ([`ss2_render::Renderer::set_viewmodel_particles`]); the effects run in a particle system of their own whose
//! space is that pass's camera space.
//!
//! **Chosen here**: the random angle (a counter); gravity and rising act along the view's own up axis (the effects
//! live in the view, they do not stay behind in the world when the player turns); a flare's colour is doubled like
//! every particle's; a casing starts where its slot is *seen* (the pass has its own field of view); no casings are
//! thrown or drawn while no weapon is drawn (zoomed, behind the player, in a cutscene), and a change of weapon takes
//! the last one's away.
//!
//! **A slot's bone is found by its name** (`AttachmentChild::parent_among`, as for every slot of every model): the
//! weapon models' skeletons are external files, whose bone ids are not the numbers the model stores (by id, the
//! Colt's muzzle would sit on its `Hand` bone and the minigun's behind the eye). A slot that names no bone (the
//! cannon's `Muzzle`) is on the model itself.
//!
//! **Presentation only**: it is told of shots and reads the view model's pose; nothing reaches the game.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_ans::{AnimEvent, AnimSet, Animation, EventValue};
use ss2_format_fx::pfx::Effect;
use ss2_format_mdl::{AnimSetSource, AttachedModel, AttachmentChild, MeshSource, Model};
use ss2_format_mtr::Param;
use ss2_game::combat_fx_data;
use ss2_particles::{EffectHandle, Owner, ParticleSystem, Placement, SystemConfig};
use ss2_render::{Renderer, TextureHandle};
use ss2_render_api::particles::{ParticleBatch, ParticleBlend, ParticleFrame, ParticleVertex};
use ss2_render_api::{Camera, Projection};
use ss2_vfs::{Vfs, VfsPath};

use crate::beam_view::BeamModel;
use crate::particles_view::{EffectFiles, load_file};

/// The animation event that flashes a slot.
const FLASH_EVENT: &str = "CRenderMuzzleFlashAnimEvent";
/// The animation event that plays an effect of the model's scheme at a slot.
const EFFECT_EVENT: &str = "CSamEffectAnimEvent";
/// The same, for the weapon of one hand.
const ONE_HAND_EVENT: &str = "CPlayerWeaponEffectForOneHandAnimEvent";
/// `PlayerHand` of the right hand.
const RIGHT_HAND: i64 = 1;
/// `PlayerHand` of the left hand.
const LEFT_HAND: i64 = 0;
/// The slot of the model a shot leaves from (`docs/re/projectile-launch.md` section 2.2).
const BARREL: &str = "Barrel01";
/// Where the casings' pictures are: an emitter that draws from one of them is a casing.
const CASING_TEXTURES: &str = "textures/effects/bullets/";
/// The picture of every retail casing, read with the level so that no shot has to.
const CASING_TEXTURE: &str = "Content/SeriousSam2/Textures/Effects/Bullets/UziBullets.tex";
/// The most casing effects at once (the oldest is dropped): a hand's fire for a casing's whole life.
const MAX_CASINGS: usize = 64;
/// The most particles of the muzzle's effects at once.
const BUDGET: usize = 2_000;
/// The most effects of the muzzle at once (the oldest is dropped).
const MAX_EFFECTS: usize = 48;

/// One triangle corner of a flare, in the flare model's own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Corner {
    pub(crate) position: Vec3,
    pub(crate) uv: [f32; 2],
}

/// What the flare in a slot looks like.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Flare {
    /// How its model blends.
    pub(crate) blend: ParticleBlend,
    /// Its material's colour (RGBA).
    pub(crate) color: [u8; 4],
    /// Its material's base texture.
    pub(crate) texture: Option<String>,
    /// Its triangles, three corners each.
    pub(crate) corners: Vec<Corner>,
}

/// A slot of a view model that a shot uses.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShotSlot {
    /// The model's own slot: its name, bone, placement on the bone and the stretch of what fills it.
    pub(crate) child: AttachmentChild,
    /// What a flash of it looks like; `None` for an empty slot.
    pub(crate) flare: Option<Flare>,
}

/// What one event of the `Fire` animation does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ShotAction {
    /// Flash the slot's flare for a frame.
    Flash,
    /// Play the effect file, attached to the slot or left where the slot was.
    Effect {
        /// The `.pfx`.
        path: String,
        /// Whether it follows the slot.
        attached: bool,
    },
    /// Throw these casings from the slot into the world.
    Casing(Arc<Effect>),
}

/// One event of a shot.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShotEvent {
    /// Seconds after the shot.
    pub(crate) delay: f32,
    /// The slot, an index into [`WeaponShots::slots`].
    pub(crate) slot: usize,
    /// What happens there.
    pub(crate) action: ShotAction,
}

/// What every shot of one weapon shows.
#[derive(Clone, Debug, Default)]
pub(crate) struct WeaponShots {
    /// The slots the events name.
    pub(crate) slots: Vec<ShotSlot>,
    /// The events.
    pub(crate) events: Vec<ShotEvent>,
    /// Their effect files, read with the model.
    pub(crate) effects: EffectFiles,
    /// What was named but not found, for the log and the census.
    pub(crate) missing: Vec<String>,
    /// The slot a projectile leaves from (`Barrel01`, T09-192); `None` for a model without one.
    pub(crate) barrel: Option<ShotSlot>,
    /// The beam of the beam gun, drawn while it is on at the barrel (T09-156, [`crate::beam_view`]).
    pub(crate) beam: Option<Arc<BeamModel>>,
    /// The pictures of all these on the GPU, as [`Muzzle`] names them: with the weapon, not at its first shot (T03-109).
    pub(crate) pictures: Arc<BTreeMap<String, Option<TextureHandle>>>,
}

/// The name [`Muzzle`] keeps picture `i` of a beam under.
fn beam_picture(i: usize) -> String {
    format!("<beam {i}>")
}

impl WeaponShots {
    /// The pictures of the flares and the effects, by path.
    pub(crate) fn named_pictures(&self) -> BTreeSet<String> {
        let flares = self.slots.iter().filter_map(|s| s.flare.as_ref());
        let flares = flares.filter_map(|flare| flare.texture.as_deref());
        let effects = self.effects.values().flatten();
        let effects = effects.flat_map(|effect| effect.referenced_files());
        flares.chain(effects).map(str::to_ascii_lowercase).collect()
    }

    /// The pictures of the beam put on the GPU, with the names [`Muzzle`] keeps them under.
    pub(crate) fn beam_pictures(
        &self,
        renderer: &mut Renderer,
    ) -> Vec<(String, Option<TextureHandle>)> {
        let textures = self.beam.iter().flat_map(|beam| &beam.textures).enumerate();
        textures
            .map(|(i, data)| {
                let texture = renderer
                    .supports(data.format)
                    .then(|| renderer.create_texture_whole(data).ok())
                    .flatten();
                (beam_picture(i), texture)
            })
            .collect()
    }

    /// The flashes of a shot: when (seconds after it) and the name of the slot each flashes. The view behind the
    /// player shows them on the weapon in his hand, at its slot of the same name (T09-223, `crate::puppet_render::
    /// PlayerBody`).
    pub(crate) fn flash_slots(&self) -> Vec<(f32, String)> {
        self.events
            .iter()
            .filter(|e| e.action == ShotAction::Flash)
            .filter_map(|e| Some((e.delay, self.slots.get(e.slot)?.child.name.clone())))
            .collect()
    }

    /// Whether a shot flashes a flare.
    #[cfg(test)]
    pub(crate) fn flashes(&self) -> bool {
        self.events.iter().any(|e| {
            e.action == ShotAction::Flash
                && self.slots.get(e.slot).is_some_and(|s| s.flare.is_some())
        })
    }
}

fn read(vfs: &dyn Vfs, path: &str) -> Result<Vec<u8>, String> {
    let vpath = VfsPath::new(path).map_err(|e| format!("{path}: {e}"))?;
    vfs.read(&vpath).map_err(|e| format!("{path}: {e}"))
}

/// The animations of the model at `model_path`, set by set.
///
/// # Errors
/// The model or one of its animation sets cannot be read.
pub(crate) fn animations(vfs: &dyn Vfs, model_path: &str) -> Result<Vec<Animation>, String> {
    let model =
        Model::from_bytes(&read(vfs, model_path)?).map_err(|e| format!("{model_path}: {e}"))?;
    let mut all = Vec::new();
    for source in &model.anim_sets {
        match source {
            AnimSetSource::Embedded(set) => all.extend(set.animations.iter().cloned()),
            AnimSetSource::External(path) => {
                let set =
                    AnimSet::from_bytes(&read(vfs, path)?).map_err(|e| format!("{path}: {e}"))?;
                all.extend(set.animations);
            }
            AnimSetSource::Unreadable(_) | AnimSetSource::None => {}
        }
    }
    Ok(all)
}

/// The animation called `name` among the animation sets of `model`.
fn animation(vfs: &dyn Vfs, model: &Model, name: &str) -> Result<Option<Animation>, String> {
    for source in &model.anim_sets {
        let set = match source {
            AnimSetSource::Embedded(set) => set.clone(),
            AnimSetSource::External(path) => {
                AnimSet::from_bytes(&read(vfs, path)?).map_err(|e| format!("{path}: {e}"))?
            }
            AnimSetSource::Unreadable(_) | AnimSetSource::None => continue,
        };
        if let Some(a) = set.animations.into_iter().find(|a| a.name == name) {
            return Ok(Some(a));
        }
    }
    Ok(None)
}

/// The flare of the model at `path`: its triangles and its first PC material's blend, colour and texture.
pub(crate) fn flare_of(vfs: &dyn Vfs, path: &str) -> Result<Flare, String> {
    let model = Model::from_bytes(&read(vfs, path)?).map_err(|e| format!("{path}: {e}"))?;
    let config = model
        .materials
        .iter()
        .flat_map(|m| &m.configs)
        .find(|c| c.platform_mask & 1 != 0);
    let blend = match config.and_then(|c| c.common_param(1)) {
        Some(Param::BlendType(code)) => ParticleBlend::from_gfu(*code),
        _ => ParticleBlend::Additive,
    };
    let color = match config.and_then(|c| c.param(1)) {
        Some(Param::Color(argb)) => {
            let [a, r, g, b] = argb.to_be_bytes();
            [r, g, b, a]
        }
        _ => [128, 128, 128, 255],
    };
    let texture = config
        .and_then(|c| c.base_color_texture())
        .map(str::to_string);
    let MeshSource::Embedded(mesh) = model.mesh() else {
        return Err(format!("{path}: the flare's mesh is not in its model"));
    };
    let lod = mesh
        .lods
        .iter()
        .find(|l| l.is_for_pc())
        .ok_or_else(|| format!("{path}: no mesh for the PC"))?;
    let mut corners = Vec::new();
    for surface in &lod.surfaces {
        let uv = surface.uv_sets.first();
        for &[first, second, third] in surface.indices.as_chunks::<3>().0 {
            let corner = |i: u16| {
                Some(Corner {
                    position: Vec3::from(*surface.positions.get(usize::from(i))?),
                    uv: uv
                        .and_then(|set| set.get(usize::from(i)))
                        .copied()
                        .unwrap_or([0.0, 0.0]),
                })
            };
            if let (Some(a), Some(b), Some(c)) = (corner(first), corner(second), corner(third)) {
                corners.extend([a, b, c]);
            }
        }
    }
    if corners.is_empty() {
        return Err(format!("{path}: the flare has no triangles"));
    }
    Ok(Flare {
        blend,
        color,
        texture,
        corners,
    })
}

/// The whole number an event member holds.
fn number(event: &AnimEvent, name: &str) -> Option<i64> {
    match event.param(name)? {
        EventValue::Int(v) => Some(*v),
        _ => None,
    }
}

/// A slot that is a bone of the skeleton itself: on that bone, with no offset, and no model in it.
fn bone_slot(bone: &str) -> AttachmentChild {
    AttachmentChild {
        name: bone.to_owned(),
        parent_bone: 1,
        parent_name: bone.to_owned(),
        rotation: Quat::IDENTITY,
        translation: Vec3::ZERO,
        scale: Vec3::ONE,
        model: AttachedModel::None,
        hidden: false,
    }
}

/// What the shots of the view model at `model_path` show, from the events of its animation `fire`.
///
/// # Errors
/// The model or its animation sets cannot be read.
pub(crate) fn weapon_shots(
    vfs: &dyn Vfs,
    model_path: &str,
    fire: &str,
    left: bool,
) -> Result<WeaponShots, String> {
    let bytes = read(vfs, model_path)?;
    let model = Model::from_bytes(&bytes).map_err(|e| format!("{model_path}: {e}"))?;
    let mut shots = WeaponShots {
        barrel: model
            .children
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(BARREL))
            .map(|child| ShotSlot {
                child: child.clone(),
                flare: None,
            }),
        ..WeaponShots::default()
    };
    // The effect files whole, as read; `shots.effects` gets what of each stays in the view.
    let mut files = EffectFiles::new();
    let Some(animation) = animation(vfs, &model, fire)? else {
        return Ok(shots);
    };
    for event in &animation.events {
        let (slot_name, effect_name) = match event.class.as_str() {
            FLASH_EVENT => (event.name_param("rmfae_idAttachment"), None),
            EFFECT_EVENT | ONE_HAND_EVENT => {
                if event.class == ONE_HAND_EVENT
                    && number(event, "pwehae_phPlayerHand")
                        != Some(if left { LEFT_HAND } else { RIGHT_HAND })
                {
                    continue;
                }
                let Some(effect) = event.name_param("seae_idEffect") else {
                    continue;
                };
                (event.name_param("seae_idLocationAttachment"), Some(effect))
            }
            _ => continue,
        };
        let Some(slot_name) = slot_name else { continue };
        let slot = match shots.slots.iter().position(|s| s.child.name == slot_name) {
            Some(i) => i,
            None => {
                // T13-003: a name that is no slot of the model is taken for a bone of its skeleton (Renovation's Colt throws
                // its casings from the bone `Colt`); a name that is neither finds no place at the pose and shows nothing.
                // **Stand-in**: the original's rule for such a name was not checked.
                let found = model.children.iter().find(|c| c.name == slot_name);
                let on_bone;
                let child = match found {
                    Some(child) => child,
                    None => {
                        on_bone = bone_slot(slot_name);
                        &on_bone
                    }
                };
                let flare = match &child.model {
                    AttachedModel::External(path) => match flare_of(vfs, path) {
                        Ok(f) => Some(f),
                        Err(e) => {
                            shots.missing.push(e);
                            None
                        }
                    },
                    _ => None,
                };
                shots.slots.push(ShotSlot {
                    child: child.clone(),
                    flare,
                });
                shots.slots.len() - 1
            }
        };
        let frames = event.frame - animation.first_frame as f32;
        let delay = (frames * animation.seconds_per_frame).max(0.0);
        let mut push = |action| {
            shots.events.push(ShotEvent {
                delay,
                slot,
                action,
            });
        };
        match effect_name {
            None => push(ShotAction::Flash),
            Some(name) => {
                let alternatives = combat_fx_data::model_effects(vfs, &bytes, name)?;
                let Some(chosen) = alternatives.first() else {
                    shots.missing.push(format!("scheme event {name}"));
                    continue;
                };
                let path = chosen.effect.clone();
                let Some(effect) = load_file(&mut files, vfs, &path) else {
                    shots.missing.push(path);
                    continue;
                };
                let (casings, rest) = split_casings(&effect);
                if let Some(casings) = casings {
                    push(ShotAction::Casing(Arc::new(casings)));
                }
                if let Some(rest) = rest {
                    shots
                        .effects
                        .insert(path.to_ascii_lowercase(), Some(Arc::new(rest)));
                    push(ShotAction::Effect {
                        path,
                        attached: number(event, "seae_bAttachedToParent") != Some(0),
                    });
                }
            }
        }
    }
    Ok(shots)
}

/// `effect` as its casing emitters and the rest; `None` for a part with no emitter.
pub(crate) fn split_casings(effect: &Effect) -> (Option<Effect>, Option<Effect>) {
    let part = |casing: bool| {
        let mut out = effect.clone();
        out.particle_effects.retain(|p| {
            let texture = p.texture.texture.as_deref().unwrap_or_default();
            texture.to_ascii_lowercase().contains(CASING_TEXTURES) == casing
        });
        (!out.particle_effects.is_empty()).then_some(out)
    };
    (part(true), part(false))
}

/// The two views a casing lives between: the world's, and the viewmodel pass it is drawn in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sight {
    /// The player's view of the world.
    pub(crate) camera: Camera,
    /// The window's width over its height.
    pub(crate) aspect: f32,
    /// The horizontal field of view (radians) the weapon is drawn with.
    pub(crate) pass_fov_x: f32,
}

impl Sight {
    /// How much wider the world's view is than the pass's: a point keeps its pixel and depth between the two when
    /// its sideways and up are scaled by this. `None` for a camera that is not a perspective.
    fn widening(&self) -> Option<f32> {
        let Projection::Perspective { fov_y, .. } = self.camera.projection else {
            return None;
        };
        let k = (fov_y * 0.5).tan() * self.aspect / (self.pass_fov_x * 0.5).tan();
        (k.is_finite() && k > 0.0).then_some(k)
    }

    /// Where in the world a place of the pass is seen.
    pub(crate) fn to_world(self, place: Placement) -> Option<Placement> {
        let k = self.widening()?;
        let p = place.position;
        let position =
            self.camera.position + self.camera.rotation * Vec3::new(p.x * k, p.y * k, p.z);
        position.is_finite().then(|| Placement {
            position,
            rotation: (self.camera.rotation * place.rotation).normalize(),
        })
    }

    /// Where in the pass a point of the world is drawn.
    pub(crate) fn to_pass(self, world: Vec3) -> Option<Vec3> {
        let k = self.widening()?;
        let local = self.camera.rotation.inverse() * (world - self.camera.position);
        Some(Vec3::new(local.x / k, local.y / k, local.z))
    }
}

/// What the muzzle's effects read of the view model as it is posed now.
pub(crate) trait ViewModelSlots {
    /// What its shots show.
    fn shots(&self) -> &WeaponShots;
    /// The slot's placement in the viewmodel pass's camera space at `time`.
    fn slot_matrix(&self, slot: &ShotSlot, time: f32) -> Option<Mat4>;
    /// How many times as long as its own the shot's animation plays (T09-480): the delays of its events scale
    /// with it.
    fn shot_stretch(&self) -> f32 {
        1.0
    }
}

/// The triangles of one flash, in the viewmodel pass's camera space.
struct FlashDraw {
    texture: Option<String>,
    blend: ParticleBlend,
    vertices: Vec<ParticleVertex>,
}

/// A shot waiting to show what it shows.
#[derive(Clone, Copy, Debug)]
struct Pending {
    due: f32,
    event: usize,
}

/// The muzzle of the weapon in the player's hands.
pub(crate) struct Muzzle {
    system: ParticleSystem,
    pending: Vec<Pending>,
    /// Running effects, oldest first, each with the slot it follows.
    effects: Vec<(EffectHandle, Option<usize>)>,
    /// This frame's flashes: the slot and its angle.
    flashes: Vec<(usize, f32)>,
    /// The casings, in world space.
    casings: ParticleSystem,
    /// Their effects, oldest first.
    thrown: Vec<EffectHandle>,
    /// The views of the last update.
    sight: Option<Sight>,
    /// The time of the last update.
    last: Option<f32>,
    rolls: u64,
    /// The effects' textures by path (`None`: it could not be loaded), for one world generation.
    textures: BTreeMap<String, Option<TextureHandle>>,
    textures_for: Option<u64>,
    /// Those of the weapon last held ([`WeaponShots::pictures`]), which are among them.
    given: Arc<BTreeMap<String, Option<TextureHandle>>>,
    quads: ParticleFrame<u32>,
    /// The beam gun's beam while it is on.
    beam: Option<BeamRun>,
}

/// A beam that is on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BeamRun {
    /// When it started (the animation clock of its model).
    since: f32,
    /// How long it is, from the last damage tick; `None` before the first.
    length: Option<f32>,
}

impl Default for Muzzle {
    fn default() -> Self {
        Self {
            system: ParticleSystem::new(SystemConfig {
                budget: BUDGET,
                per_emitter_cap: BUDGET / 2,
            }),
            pending: Vec::new(),
            effects: Vec::new(),
            flashes: Vec::new(),
            casings: ParticleSystem::new(SystemConfig {
                budget: BUDGET,
                per_emitter_cap: BUDGET / 2,
            }),
            thrown: Vec::new(),
            sight: None,
            last: None,
            rolls: 0,
            textures: BTreeMap::new(),
            textures_for: None,
            given: Arc::default(),
            quads: ParticleFrame::default(),
            beam: None,
        }
    }
}

impl Muzzle {
    /// The original's particle amount for the flashes, smoke and casings ([`ParticleSystem::set_bias`]).
    pub(crate) fn set_particle_bias(&mut self, bias: f32) {
        self.system.set_bias(bias);
        self.casings.set_bias(bias);
    }
}

/// An angle in 0 to 2 pi for choice `n` (SplitMix64's mixer).
pub(crate) fn angle(n: u64) -> f32 {
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 40) as f32 / (1u32 << 24) as f32 * std::f32::consts::TAU
}

pub(crate) fn owner_of(matrix: Mat4) -> Option<Owner> {
    let (_, rotation, position) = matrix.to_scale_rotation_translation();
    (position.is_finite() && rotation.is_finite()).then(|| Owner {
        placement: Placement { position, rotation },
        ..Owner::default()
    })
}

impl Muzzle {
    /// Another weapon is in hand (or none): forget what the last one showed.
    pub(crate) fn clear(&mut self) {
        self.system.clear();
        self.pending.clear();
        self.effects.clear();
        self.flashes.clear();
        self.casings.clear();
        self.thrown.clear();
        self.beam = None;
    }

    /// The beam gun's beam came on at `time` (`StartBeam`): its model starts its loop.
    pub(crate) fn beam_started(&mut self, time: f32) {
        self.beam = Some(BeamRun {
            since: time,
            length: None,
        });
    }

    /// Whether the beam is on.
    #[cfg(test)]
    pub(crate) const fn beam_on(&self) -> bool {
        self.beam.is_some()
    }

    /// A damage tick of the beam reached `length` metres (`SetBeamLength`).
    pub(crate) fn beam_length(&mut self, length: f32) {
        if let Some(run) = &mut self.beam {
            run.length = length.is_finite().then_some(length.max(0.0));
        }
    }

    /// The beam went off (`StopBeam`).
    pub(crate) fn beam_stopped(&mut self) {
        self.beam = None;
    }

    /// The weapon of `model` fired at `time`.
    pub(crate) fn fired(&mut self, model: &dyn ViewModelSlots, time: f32) {
        for (i, event) in model.shots().events.iter().enumerate() {
            self.pending.push(Pending {
                due: time + event.delay * model.shot_stretch(),
                event: i,
            });
        }
    }

    /// Move to `time`: start what is due, move the effects with their slots, step them. The flashes are those due
    /// since the last call, and last only until the next. `sight` places the casings; with none, none is thrown.
    pub(crate) fn update(&mut self, model: &dyn ViewModelSlots, time: f32, sight: Option<Sight>) {
        self.sight = sight;
        let dt = self.last.map_or(0.0, |last| (time - last).clamp(0.0, 0.25));
        self.last = Some(time);
        self.flashes.clear();
        let shots = model.shots();
        let (due, waiting): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|p| p.due <= time);
        self.pending = waiting;
        for pending in due {
            let Some(event) = shots.events.get(pending.event) else {
                continue;
            };
            let Some(slot) = shots.slots.get(event.slot) else {
                continue;
            };
            self.rolls += 1;
            match &event.action {
                ShotAction::Flash => {
                    if !self.flashes.iter().any(|(s, _)| *s == event.slot) {
                        self.flashes.push((event.slot, angle(self.rolls)));
                    }
                }
                ShotAction::Casing(effect) => {
                    let Some(owner) = model
                        .slot_matrix(slot, time)
                        .and_then(owner_of)
                        .and_then(|owner| sight?.to_world(owner.placement))
                        .map(|placement| Owner {
                            placement,
                            ..Owner::default()
                        })
                    else {
                        continue;
                    };
                    self.thrown.retain(|h| self.casings.instance(*h).is_some());
                    while self.thrown.len() >= MAX_CASINGS {
                        let oldest = self.thrown.remove(0);
                        self.casings.remove(oldest);
                    }
                    let handle =
                        self.casings
                            .spawn(effect.clone(), owner, 1.0, self.rolls, true, true);
                    self.thrown.push(handle);
                }
                ShotAction::Effect { path, attached } => {
                    let Some(owner) = model.slot_matrix(slot, time).and_then(owner_of) else {
                        continue;
                    };
                    let Some(effect) = effect_of(&shots.effects, path) else {
                        continue;
                    };
                    while self.effects.len() >= MAX_EFFECTS {
                        let (oldest, _) = self.effects.remove(0);
                        self.system.remove(oldest);
                    }
                    let handle = self
                        .system
                        .spawn(effect, owner, 1.0, self.rolls, true, true);
                    self.effects.push((handle, attached.then_some(event.slot)));
                }
            }
        }
        self.effects
            .retain(|(h, _)| self.system.instance(*h).is_some());
        for (handle, slot) in &self.effects {
            let owner = slot
                .and_then(|s| shots.slots.get(s))
                .and_then(|s| model.slot_matrix(s, time))
                .and_then(owner_of);
            if let Some(owner) = owner {
                self.system.set_owner(*handle, owner);
            }
        }
        self.system.update(dt, Vec3::ZERO);
        let eye = sight.map_or(Vec3::ZERO, |s| s.camera.position);
        self.casings.update(dt, eye);
    }

    /// The flashes of this frame, as slots and angles.
    #[cfg(test)]
    pub(crate) fn flashes(&self) -> &[(usize, f32)] {
        &self.flashes
    }

    /// How many particles are alive.
    #[cfg(test)]
    pub(crate) fn live_particles(&self) -> usize {
        self.system.live_particles()
    }

    /// How many casings are alive.
    #[cfg(test)]
    pub(crate) fn live_casings(&self) -> usize {
        self.casings.live_particles()
    }

    /// The effects running.
    #[cfg(test)]
    pub(crate) fn effect_count(&self) -> usize {
        self.effects.len()
    }

    /// The triangles of this frame's flashes.
    fn flares(&self, model: &dyn ViewModelSlots, time: f32) -> Vec<FlashDraw> {
        self.flashes
            .iter()
            .filter_map(|&(index, roll)| {
                let slot = model.shots().slots.get(index)?;
                let flare = slot.flare.as_ref()?;
                let place = model.slot_matrix(slot, time)?
                    * Mat4::from_rotation_z(roll)
                    * Mat4::from_scale(slot.child.scale);
                Some(FlashDraw {
                    texture: flare.texture.clone(),
                    blend: flare.blend,
                    vertices: flare
                        .corners
                        .iter()
                        .map(|c| ParticleVertex {
                            position: place.transform_point3(c.position).to_array(),
                            uv: c.uv,
                            color: flare.color,
                        })
                        .collect(),
                })
            })
            .collect()
    }

    /// The texture at `path` on the GPU, loaded the first time (a failure is logged once: drawn white).
    fn texture(
        &mut self,
        renderer: &mut Renderer,
        vfs: Option<&dyn Vfs>,
        path: &str,
    ) -> Option<TextureHandle> {
        crate::particles_view::picture(&mut self.textures, renderer, vfs, path)
    }

    /// Hand this frame's flashes and particles to the viewmodel pass of `renderer`.
    #[cfg(test)]
    pub(crate) fn draw(
        &mut self,
        renderer: &mut Renderer,
        vfs: Option<&dyn Vfs>,
        model: Option<&dyn ViewModelSlots>,
        time: f32,
    ) {
        let mut out = ParticleFrame::default();
        self.append(renderer, vfs, model, time, &mut out);
        self.send(renderer, &out);
    }

    /// Add this frame's flashes and particles to `out`, for a pass that two muzzles share.
    pub(crate) fn append(
        &mut self,
        renderer: &mut Renderer,
        vfs: Option<&dyn Vfs>,
        model: Option<&dyn ViewModelSlots>,
        time: f32,
        out: &mut ParticleFrame<TextureHandle>,
    ) {
        let generation = renderer.world_generation();
        if self.textures_for != Some(generation) {
            self.textures.clear();
            self.textures_for = Some(generation);
            self.given = Arc::default();
        }
        // Read on the level's first frame, not at the first shot.
        self.texture(renderer, vfs, CASING_TEXTURE);
        if let Some(model) = model {
            // T03-109: those that came with the weapon.
            let given = &model.shots().pictures;
            if !Arc::ptr_eq(given, &self.given) {
                self.given = Arc::clone(given);
                let given = given.iter().map(|(path, texture)| (path.clone(), *texture));
                self.textures.extend(given);
            }
            self.append_casings(renderer, vfs, out);
            // The pass's own camera space: an eye at the origin looking down -Z.
            self.system.build_frame(&Camera::default(), &mut self.quads);
            let base = out.vertices.len() as u32;
            out.vertices.extend_from_slice(&self.quads.vertices);
            for b in self.quads.batches.clone() {
                let path = b
                    .texture
                    .and_then(|k| self.system.textures().get(k as usize))
                    .cloned();
                let texture = path.and_then(|p| self.texture(renderer, vfs, &p));
                out.batches.push(ParticleBatch {
                    tiled: false,
                    texture,
                    blend: b.blend,
                    vertices: base + b.vertices.start..base + b.vertices.end,
                });
            }
            self.append_beam(renderer, model, time, out);
            // The flares last: they are in front of their own smoke.
            for flash in self.flares(model, time) {
                let texture = flash.texture.and_then(|p| self.texture(renderer, vfs, &p));
                let start = out.vertices.len() as u32;
                out.vertices.extend(flash.vertices);
                out.batches.push(ParticleBatch {
                    tiled: false,
                    texture,
                    blend: flash.blend,
                    vertices: start..out.vertices.len() as u32,
                });
            }
        }
    }

    /// Add the beam, if it is on, to `out`.
    fn append_beam(
        &mut self,
        renderer: &mut Renderer,
        model: &dyn ViewModelSlots,
        time: f32,
        out: &mut ParticleFrame<TextureHandle>,
    ) {
        let shots = model.shots();
        let (Some(run), Some(beam), Some(barrel)) = (self.beam, &shots.beam, &shots.barrel) else {
            return;
        };
        let Some(length) = run.length.filter(|l| *l > 0.0) else {
            return;
        };
        let Some(place) = model.slot_matrix(barrel, time) else {
            return;
        };
        for draw in beam.draws(place, length, (time - run.since).max(0.0)) {
            let texture = draw.texture.and_then(|i| {
                let data = beam.textures.get(i as usize)?;
                *self
                    .textures
                    .entry(beam_picture(i as usize))
                    .or_insert_with(|| {
                        renderer
                            .supports(data.format)
                            .then(|| renderer.create_texture_whole(data).ok())
                            .flatten()
                    })
            });
            let start = out.vertices.len() as u32;
            out.vertices.extend(draw.vertices);
            out.batches.push(ParticleBatch {
                tiled: true,
                texture,
                blend: draw.blend,
                vertices: start..out.vertices.len() as u32,
            });
        }
    }

    /// Add the casings to `out`: built as the world's camera sees them, then moved to the same pixels of the pass.
    fn append_casings(
        &mut self,
        renderer: &mut Renderer,
        vfs: Option<&dyn Vfs>,
        out: &mut ParticleFrame<TextureHandle>,
    ) {
        let Some(sight) = self.sight else { return };
        if sight.widening().is_none() {
            return;
        }
        self.casings.build_frame(&sight.camera, &mut self.quads);
        let base = out.vertices.len() as u32;
        out.vertices.extend(self.quads.vertices.iter().map(|v| {
            ParticleVertex {
                position: sight
                    .to_pass(Vec3::from(v.position))
                    .unwrap_or_default()
                    .to_array(),
                ..*v
            }
        }));
        for b in self.quads.batches.clone() {
            let path = b
                .texture
                .and_then(|k| self.casings.textures().get(k as usize))
                .cloned();
            let texture = path.and_then(|p| self.texture(renderer, vfs, &p));
            out.batches.push(ParticleBatch {
                tiled: false,
                texture,
                blend: b.blend,
                vertices: base + b.vertices.start..base + b.vertices.end,
            });
        }
    }

    /// Hand `frame` to the viewmodel pass.
    pub(crate) fn send(&mut self, renderer: &mut Renderer, frame: &ParticleFrame<TextureHandle>) {
        if let Err(e) = renderer.set_viewmodel_particles(frame) {
            tracing::warn!(error = %e, "muzzle flash not drawn");
            self.textures_for = None;
        }
    }
}

fn effect_of(files: &EffectFiles, path: &str) -> Option<Arc<Effect>> {
    files.get(&path.to_ascii_lowercase()).cloned().flatten()
}

#[cfg(test)]
#[path = "muzzle_tests.rs"]
mod tests;
