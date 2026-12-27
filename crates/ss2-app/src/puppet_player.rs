//! Sam's own body, drawn while the view is behind him (T09-222, T09-223, `ss2_game::third_person`).
//!
//! A child of [`super`] so it can use its private model cache, draw builder and tool placement. The body's draws
//! are added (hidden) to the renderer's skinned pool whenever the puppets' part of it is rebuilt ([`PlayerBody::add`]);
//! every frame [`PlayerBody::update`] either places and poses them, by the clips
//! [`ss2_game::third_person::BodyAnimation`] chooses, or hides them. The pose is three layers, each laid over the
//! bones its clip has keys for (`crate::script_anim::lay_over`): the legs' clip, the scheme's upper-body override for
//! the weapons held (`Body_2Hands_IdleFight` with two Colts), and the actions (a weapon's draw, by its weight). The
//! weapons in his hands are the weapons' character tools (`PlayerWeapon_Colt_R.ctl` and the like), drawn on the
//! model's attachment slot or bone the tool names, like a character's tools ([`PlayerBody::tool_batches`]), growing
//! from nothing while they are drawn.
//!
//! **Muzzle flashes** (T09-223). A shot's flash events (the view model's `Fire` clip, `crate::muzzle`) flash, while
//! the view is behind him, the slot of the same name of the weapon in that hand (the Colt's `Colt_TP.mdl` has a
//! `Muzzle` slot with the `Flare02.mdl` flare, as its view model has): a copy of the slot's flare, turned by a random
//! angle about its length, for one frame, as the original's flash event does to both models. They are drawn with
//! the world's blended particles ([`PlayerBody::flash_glow`]). The particle effects of the shot stay on the view
//! model, as in the original.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use ss2_core::math::Quat;
use ss2_format_mdl::{AttachedModel, Model, SlotParent};
use ss2_game::entities::PlayerCorpse;
use ss2_game::items::PowerUpIndex;
use ss2_game::moving_anim::pose;
use ss2_game::play::PlaySession;
use ss2_game::player_look::{self, PlayerLook};
use ss2_game::power_up_looks::Worn;
use ss2_game::third_person::{self, BodyAnimation, DrawnTool, PLAYER_MODEL, PLAYER_PARAMS};
use ss2_render_api::particles::ParticleVertex;

use super::*;
use crate::load_ahead::Prepared;
use crate::muzzle::{Flare, flare_of};
use crate::outline_shadow::Pose;
use crate::projectile_render::GlowRun;
use crate::script_anim::{lay_over, mix_pose};

/// `pose` cross-faded from the pose shown before it: a fade starts from `shown` when `changed`, and runs `lerp`
/// seconds, `dt` more each call.
fn cross_fade(
    fading: &mut Option<(Vec<BoneTransform>, f32)>,
    shown: &[BoneTransform],
    mut pose: Vec<BoneTransform>,
    changed: bool,
    dt: f32,
    lerp: f32,
) -> Vec<BoneTransform> {
    if changed && !shown.is_empty() && shown.len() == pose.len() && lerp > 0.0 {
        *fading = Some((shown.to_vec(), 0.0));
    }
    if let Some((from, elapsed)) = fading {
        *elapsed += dt;
        let factor = *elapsed / lerp.max(f32::EPSILON);
        if factor >= 1.0 {
            *fading = None;
        } else {
            let mut mixed = from.clone();
            mix_pose(&mut mixed, &pose, factor);
            pose = mixed;
        }
    }
    pose
}

/// How long, seconds, a killed player's body takes to fall over.
const FALL_SECONDS: f32 = 0.6;

/// How far, metres, the fallen body is lifted so that its back lies on the floor (the fall turns it about the feet).
const LIE_LIFT: f32 = 0.2;

/// How far a body dead for `dead_for` seconds has fallen over, 0 (standing) to 1 (lying on its back).
pub(crate) fn fall_progress(dead_for: f32) -> f32 {
    let t = (dead_for / FALL_SECONDS).clamp(0.0, 1.0);
    // Slow at first, then it drops.
    t * t
}

/// Where a body with its feet at `feet`, turned `yaw`, dead for `dead_for` seconds is (T08-065), when its model has
/// no clip to fall with.
pub(crate) fn fallen_transform(feet: Vec3, yaw: f32, dead_for: f32) -> Mat4 {
    let fall = fall_progress(dead_for);
    let turn =
        Quat::from_rotation_y(yaw) * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2 * fall);
    Mat4::from_rotation_translation(turn, feet + Vec3::Y * (LIE_LIFT * fall))
}

/// Where a hidden draw sits: far below any level, outside every view.
fn hidden() -> Mat4 {
    Mat4::from_translation(Vec3::new(0.0, -100_000.0, 0.0))
}

/// A slot of a weapon's third-person model that a shot flashes.
struct FlashSlot {
    /// The slot's name.
    name: String,
    /// Where it is in the model, the model at rest.
    place: Mat4,
    /// The stretch of what fills it.
    scale: Vec3,
    flare: Flare,
}

/// A flash due on the weapon of one hand.
struct PendingFlash {
    due: f32,
    left: bool,
    slot: String,
}

/// What the bodies of the players are made from, read once for all of them: reading a player model's clips or a
/// weapon's flares held the frame a player joined in, or fired in, for up to a tenth of a second.
#[derive(Default)]
pub(crate) struct PlayerParts {
    /// The animation at rest of each player model, by its path (`None`: it has none).
    animations: BTreeMap<String, Option<BodyAnimation>>,
    /// The flashing slots of each weapon model, by the tool's path in lower case (`None`: the model has none).
    flash_slots: BTreeMap<String, Option<Vec<FlashSlot>>>,
    /// The tools each weapon puts in the right and the left hand.
    tools: BTreeMap<u16, [Option<DrawnTool>; 2]>,
    /// The flares' pictures by path, for one world generation.
    pictures: BTreeMap<String, Option<TextureHandle>>,
    pictures_for: Option<u64>,
    /// The beam of a beam gun seen from outside.
    beam: beam::BeamParts,
    /// Where a character that was chosen after the level began is read from, on a thread of its own (T03-098).
    background: Option<Arc<dyn Vfs>>,
    /// The bodies being read that way, by the model's path.
    building: BTreeMap<String, Building>,
}

/// A body read and built on a thread: the model, and the animation at rest that [`PlayerBody::update`] asks for.
type BuiltBody = (Option<StandaloneModel>, Option<BodyAnimation>);

/// Read a body's model and rest animation. A file that makes the readers panic (T07-096) is a body that cannot be drawn: the answer is
/// `(None, None)`, which the frame sees as failed. Without this the thread ended with nothing left in its place and the body stayed
/// "being read" for ever, a player that is never drawn and nothing in the log to say why.
fn read_body_guarded(vfs: &dyn Vfs, model_path: &str) -> BuiltBody {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let model = read_puppet_model(vfs, model_path);
        let animation = BodyAnimation::load(vfs, model_path, PLAYER_PARAMS);
        (model, animation)
    }))
    .unwrap_or_else(|panic| {
        tracing::warn!(
            model = model_path,
            "reading a player's body panicked ({}); it is not drawn",
            ss2_core::crash::payload_message(&*panic)
        );
        (None, None)
    })
}

/// The place a thread leaves its [`BuiltBody`] in.
type Building = Arc<Mutex<Option<BuiltBody>>>;

/// How a body's model stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BodyState {
    /// Read and on the GPU.
    Ready,
    /// A thread is reading it.
    Building,
    /// It cannot be drawn.
    Failed,
}

impl PlayerParts {
    /// Read bodies that are first asked for in play on a thread of their own, from `vfs`.
    pub(crate) fn read_in_background(&mut self, vfs: Arc<dyn Vfs>) {
        self.background.get_or_insert(vfs);
    }

    /// The animation of the player model at `path`, at rest.
    fn animation(&mut self, vfs: &dyn Vfs, path: &str) -> Option<BodyAnimation> {
        self.animations
            .entry(path.to_string())
            .or_insert_with(|| {
                crate::load_ahead::memo("body animation", &crate::load_ahead::key_of(path), || {
                    BodyAnimation::load(vfs, path, PLAYER_PARAMS)
                })
            })
            .clone()
    }

    /// The tools `weapon` puts in the right and the left hand, read the first time.
    fn tools(&mut self, vfs: &dyn Vfs, weapon: u16) -> &[Option<DrawnTool>; 2] {
        self.tools.entry(weapon).or_insert_with(|| {
            crate::load_ahead::memo(TOOLS, &weapon.to_string(), || drawn_tools(vfs, weapon))
        })
    }

    /// The pictures of the flares and beams, those of another world gone.
    fn pictures(&mut self, renderer: &Renderer) -> &mut BTreeMap<String, Option<TextureHandle>> {
        let generation = renderer.world_generation();
        if self.pictures_for != Some(generation) {
            self.pictures.clear();
            self.pictures_for = Some(generation);
        }
        &mut self.pictures
    }

    /// The flare's picture at `path` on the GPU, loaded the first time (drawn white when it cannot be).
    fn picture(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        path: &str,
    ) -> Option<TextureHandle> {
        let pictures = self.pictures(renderer);
        crate::particles_view::picture(pictures, renderer, Some(vfs), path)
    }
}

/// The name the tools of a weapon are set aside under by a plan, with the weapon's number.
const TOOLS: &str = "tools in hand";

/// The tools `weapon` puts in the right and the left hand.
fn drawn_tools(vfs: &dyn Vfs, weapon: u16) -> [Option<DrawnTool>; 2] {
    let (right, left) = third_person::weapon_tools(vfs, weapon);
    [right, left].map(|path| Some(drawn_tool(vfs, &path?)))
}

/// Set the tools of `weapon` aside for the step that needs them.
pub(crate) fn plan_tools(vfs: &dyn Vfs, weapon: u16, out: &mut Prepared) {
    out.put(TOOLS, &weapon.to_string(), drawn_tools(vfs, weapon));
}

impl PuppetModelCache {
    /// Read which tools `weapon` puts in the hands and how they are drawn: asked for at every change of weapon, whether
    /// a body is seen or not (T03-109).
    pub(crate) fn read_tools(&mut self, vfs: &dyn Vfs, weapon: u16) {
        self.players.tools(vfs, weapon);
    }

    /// The slots of the weapon model of `tool` that flash. The tool itself is read by then, or its model is read here.
    fn flashes(&mut self, vfs: &dyn Vfs, tool: &str) -> &[FlashSlot] {
        let models = &self.tool_models;
        self.players
            .flash_slots
            .entry(tool.to_ascii_lowercase())
            .or_insert_with(|| {
                crate::load_ahead::memo(FLASH_SLOTS, &crate::load_ahead::key_of(tool), || {
                    read_flash_slots(vfs, tool, models)
                })
            })
            .as_deref()
            .unwrap_or_default()
    }
}

/// A weapon's model that took this long to read while playing is worth a line in the log (T03-046).
const SLOW_READ_MS: u128 = 5;

/// Read what the body of a player who looks like Sam needs, before one is in the game.
pub(crate) fn preload_body(renderer: &mut Renderer, vfs: &dyn Vfs, cache: &mut PuppetModelCache) {
    preload_look(renderer, vfs, cache, PLAYER_MODEL);
}

/// Read what the body of a player whose model is `model` needs (T03-098: a character other than Sam took 40 to 120 ms of
/// the frame in which his body first came up).
pub(crate) fn preload_look(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    cache: &mut PuppetModelCache,
    model: &str,
) {
    load_body(renderer, vfs, cache, model);
    cache.players.animation(vfs, model);
}

/// The body of the model at `path`, for a frame of play: what is read is used, and what is not yet is read by a thread
/// while the frame goes on, so that the frame does not wait for it (T03-098).
fn body_at(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    cache: &mut PuppetModelCache,
    path: &str,
) -> BodyState {
    let state = |cache: &PuppetModelCache| match cache.models.get(path) {
        Some(Some(_)) => BodyState::Ready,
        _ => BodyState::Failed,
    };
    if cache.models.contains_key(path) {
        return state(cache);
    }
    let Some(shared) = cache.players.background.clone() else {
        load_body(renderer, vfs, cache, path);
        return state(cache);
    };
    let Some(place) = cache.players.building.get(path).cloned() else {
        let place: Building = Arc::default();
        let (to, name) = (place.clone(), path.to_owned());
        let spawned = std::thread::Builder::new()
            .name("ss2-body-read".into())
            .spawn(move || {
                let built = read_body_guarded(shared.as_ref(), &name);
                *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(built);
            });
        if spawned.is_err() {
            load_body(renderer, vfs, cache, path);
            return state(cache);
        }
        cache.players.building.insert(path.to_owned(), place);
        return BodyState::Building;
    };
    let arrived = place.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some((built, animation)) = arrived else {
        return BodyState::Building;
    };
    cache.players.building.remove(path);
    cache.players.animations.insert(path.to_owned(), animation);
    let model = built.and_then(|built| upload_puppet_model(renderer, path, built, &[]));
    cache.models.insert(path.to_owned(), model);
    state(cache)
}

impl PuppetModelCache {
    /// Whether a body that was asked for in play is read, and now only waits to be drawn (or has failed).
    fn body_arrived(&self, path: &str) -> bool {
        self.players.building.get(path).is_some_and(|place| {
            place
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
        })
    }
}

/// Read what a body that holds `weapon` needs: its model in the right and the left hand and their flares.
pub(crate) fn preload_held(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    cache: &mut PuppetModelCache,
    weapon: u16,
) {
    let tools = cache.players.tools(vfs, weapon).iter().flatten();
    let tools: Vec<String> = tools.map(|tool| tool.path.clone()).collect();
    cache.load_tools(renderer, vfs, &tools);
    for tool in &tools {
        let flares = cache.flashes(vfs, tool).iter();
        let pictures: Vec<String> = flares.filter_map(|s| s.flare.texture.clone()).collect();
        for path in pictures {
            cache.players.picture(renderer, vfs, &path);
        }
    }
    if weapon == ss2_game::beam_gun::BEAM_GUN {
        cache.players.preload_beam(renderer, vfs, &tools);
    }
}

/// The name the slots of a tool that flash are set aside under by a plan, with the tool's path.
const FLASH_SLOTS: &str = "flash slots";

/// All of [`preload_held`] that needs no renderer, for a thread to do ([`crate::load_ahead_plans`]).
pub(crate) fn plan_held(vfs: &dyn Vfs, weapon: u16, out: &mut Prepared) {
    let tools = drawn_tools(vfs, weapon);
    let paths: Vec<String> = tools.iter().flatten().map(|t| t.path.clone()).collect();
    out.put(TOOLS, &weapon.to_string(), tools);
    if weapon == ss2_game::beam_gun::BEAM_GUN {
        beam::plan_beam(vfs, &paths, out);
    }
    let mut models: BTreeMap<String, ToolModel> = BTreeMap::new();
    for ctl in paths {
        let tool = VfsPath::new(&ctl).ok().and_then(|p| vfs.read(&p).ok());
        let tool = tool.and_then(|b| ss2_format_rsc::CharacterTool::from_bytes(&b).ok());
        if let Some(model) = tool.and_then(|tool| tool.model) {
            models.entry(model.to_ascii_lowercase()).or_insert_with(|| {
                let built = read_static(vfs, &model);
                let rest = built.as_ref().and_then(ToolRest::of).map(Arc::new);
                if let Some(built) = built {
                    out.put("model", &crate::load_ahead::key_of(&model), built);
                }
                ToolModel {
                    parts: Arc::default(),
                    rest,
                }
            });
        }
        let slots = read_flash_slots(vfs, &ctl, &models);
        for slot in slots.iter().flatten() {
            if let Some(path) = &slot.flare.texture {
                crate::particles_view::plan_picture(vfs, path, out);
            }
        }
        out.put(FLASH_SLOTS, &crate::load_ahead::key_of(&ctl), slots);
    }
}

/// Read and upload the player model at `path` if it is not yet; whether it can be drawn.
pub(crate) fn load_body(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    cache: &mut PuppetModelCache,
    path: &str,
) -> bool {
    if !cache.models.contains_key(path) {
        let model = load_and_upload(renderer, vfs, path, &[]);
        cache.models.insert(path.to_string(), model);
    }
    cache.models[path].is_some()
}

/// The bodies of the players in `seats`: those there are go on as they were (their pose, how long they have been dead,
/// their flashes), whoever is new gets one and whoever left loses it.
pub(crate) fn keep_seats<K: Copy + Ord>(bodies: &mut BTreeMap<K, PlayerBody>, seats: &[K]) {
    bodies.retain(|s, _| seats.contains(s));
    for seat in seats {
        bodies
            .entry(*seat)
            .or_insert_with(PlayerBody::for_other_player);
    }
}

/// Sam's draws and his animation.
#[derive(Default)]
pub(crate) struct PlayerBody {
    /// The first of his draws in the skinned pool and how many; `None` before [`Self::add`] or without a model.
    slot: Option<(usize, usize)>,
    shown: bool,
    /// His model is being read by a thread ([`body_at`]) and he is not in the pool yet.
    waiting: bool,
    animation: Option<BodyAnimation>,
    /// The animation was looked for (it is not looked for again when the model has none).
    looked: bool,
    /// The weapons the tools were read for (right hand, left hand) and whether the hands were busy.
    tools_for: Option<(Option<u16>, Option<u16>, bool)>,
    /// The `.ctl` paths of the tools in the right and the left hand.
    hands: [Option<String>; 2],
    /// Where he stands and his pose this frame, for his tools.
    transform: Mat4,
    palette: Vec<Mat4>,
    /// The pose shown at the last update, the clips (legs, override) it was made of, and the pose being faded out
    /// of since the clips last changed with the seconds it has been fading (T09-226).
    shown_pose: Vec<BoneTransform>,
    shown_clips: (Option<u32>, Option<u32>),
    fading: Option<(Vec<BoneTransform>, f32)>,
    /// The animation clock at the last update.
    clock: Option<f64>,
    pending: Vec<PendingFlash>,
    rolls: u64,
    /// The body of another player (T08-041): drawn whenever that player lives, whatever the view.
    other_player: bool,
    /// Seconds another player's body has been dead (T08-065): it falls over back first and stays until the
    /// respawn.
    dead_for: f32,
    /// Another player's dead body, carried until it lies still (T09-783).
    corpse: Option<PlayerCorpse>,
    /// The clock of the last flash another player's shot was given (T08-048), for the rate limit.
    last_remote_flash: Option<f32>,
    /// The next flash of another player's shot is on the left-hand weapon (dual weapons alternate; T08-048).
    next_flash_left: bool,
    /// The beam gun's beam (T09-730).
    beam: beam::BodyBeam,
    /// T09-009: who this player chose to look like, and the character when it is not Sam.
    look_id: String,
    look: Option<PlayerLook>,
    /// The power-ups he has, as far as they are to be seen (T04-164).
    power_ups: Vec<PowerUpIndex>,
    /// What he wears because of them, and what his draws in the pool wear.
    wears: Worn,
    built_with: Worn,
    /// One of them takes his shadow away.
    shadowless: bool,
}

/// The least time between two flashes shown for another player's shots: a held minigun sends an event every
/// 0.2 s and a flash lasts a frame, so this only guards against floods (a burst of events in one packet).
pub(crate) const REMOTE_FLASH_GAP: f32 = 0.08;

/// Whether a flash may be shown at `time` after one at `last` (T08-048).
pub(crate) fn remote_flash_due(last: Option<f32>, time: f32) -> bool {
    last.is_none_or(|l| time - l >= REMOTE_FLASH_GAP || time < l)
}

/// The draw and store terms, their blend flags and the limb of the tool at `path` (none when it cannot be read).
fn drawn_tool(vfs: &dyn Vfs, path: &str) -> DrawnTool {
    let tool = VfsPath::new(path)
        .ok()
        .and_then(|p| vfs.read(&p).ok())
        .and_then(|b| ss2_format_rsc::CharacterTool::from_bytes(&b).ok());
    DrawnTool {
        path: path.to_string(),
        draw: tool
            .as_ref()
            .map(|t| t.draw.name.clone())
            .unwrap_or_default(),
        blend: tool.as_ref().is_some_and(|t| t.draw.blend),
        store: tool
            .as_ref()
            .map(|t| t.store.name.clone())
            .unwrap_or_default(),
        store_blend: tool.as_ref().is_some_and(|t| t.store.blend),
        limb: tool.map(|t| t.limb).unwrap_or_default(),
    }
}

/// The slots of the tool's model at `ctl_path` that hold a flare, placed with the model at rest.
fn read_flash_slots(
    vfs: &dyn Vfs,
    ctl_path: &str,
    models: &BTreeMap<String, ToolModel>,
) -> Option<Vec<FlashSlot>> {
    let bytes = vfs.read(&VfsPath::new(ctl_path).ok()?).ok()?;
    let model_path = ss2_format_rsc::CharacterTool::from_bytes(&bytes)
        .ok()?
        .model?;
    let path = VfsPath::new(&model_path).ok()?;
    let model = Model::from_bytes(&vfs.read(&path).ok()?).ok()?;
    let rest = match models.get(&model_path.to_ascii_lowercase()) {
        Some(read) => read.rest.clone(),
        None => read_static(vfs, &model_path)
            .and_then(|b| ToolRest::of(&b))
            .map(Arc::new),
    };
    let slots: Vec<FlashSlot> = model
        .children
        .iter()
        .filter_map(|child| {
            let AttachedModel::External(flare) = &child.model else {
                return None;
            };
            let flare = flare_of(vfs, flare).ok()?;
            let offset = Mat4::from_rotation_translation(child.rotation, child.translation);
            let place = match rest.as_deref() {
                Some(rest) => {
                    let names = rest.names.iter().map(String::as_str);
                    match child.parent_among(names) {
                        SlotParent::Origin => offset,
                        SlotParent::Bone(bone) => {
                            attachment_transform(Mat4::IDENTITY, &rest.palette, bone, offset)?
                        }
                        SlotParent::Missing => return None,
                    }
                }
                None if child.parent_bone == 0 => offset,
                None => return None,
            };
            Some(FlashSlot {
                name: child.name.clone(),
                place,
                scale: child.scale,
                flare,
            })
        })
        .collect();
    (!slots.is_empty()).then_some(slots)
}

impl PlayerBody {
    /// Look like `id` ([`ss2_game::player_look`]) from the next [`Self::add`] on; Sam when this machine does not have it.
    pub(crate) fn wear(&mut self, vfs: &dyn Vfs, id: &str) {
        if self.look_id == id {
            return;
        }
        id.clone_into(&mut self.look_id);
        self.look = (!id.is_empty())
            .then(|| player_look::find(vfs, id))
            .flatten();
        self.forget_pose();
    }

    /// Whether the body was left out because its model was being read, and has been read now: the puppets' part of the
    /// pool is to be rebuilt to put it in.
    pub(crate) fn arrived(&self, cache: &PuppetModelCache) -> bool {
        self.waiting && cache.body_arrived(self.model())
    }

    /// These are the power-ups to be seen on him now (T04-164). Whether the puppets' part of the pool is to be rebuilt
    /// for his new look.
    pub(crate) fn has_power_ups(
        &mut self,
        looks: &PowerUpLooks,
        active: Vec<PowerUpIndex>,
    ) -> bool {
        if self.power_ups != active {
            self.wears = looks.worn(&active);
            self.shadowless = !looks.casts_shadow(&active);
            self.power_ups = active;
        }
        self.wears != self.built_with
    }

    /// The power-ups to be seen on him and where he stands, while he is drawn.
    pub(crate) fn seen_power_ups(&self) -> Option<(&[PowerUpIndex], Mat4)> {
        self.shown.then_some((&self.power_ups, self.transform))
    }

    /// Who the player chose to look like.
    pub(crate) fn look_id(&self) -> &str {
        &self.look_id
    }

    /// Nothing of the last model's animation fits another one.
    fn forget_pose(&mut self) {
        self.animation = None;
        self.looked = false;
        self.tools_for = None;
        self.shown_pose.clear();
        self.shown_clips = (None, None);
        self.fading = None;
        self.pending.clear();
    }

    /// The path of the body's model.
    fn model(&self) -> &str {
        self.look.as_ref().map_or(PLAYER_MODEL, |l| &l.model)
    }

    /// `at` with the size of the character.
    fn sized(&self, at: Mat4) -> Mat4 {
        match &self.look {
            Some(l) if l.stretch != 1.0 => at * Mat4::from_scale(Vec3::splat(l.stretch)),
            _ => at,
        }
    }

    /// The body of another seat of a hosted session.
    pub(crate) fn for_other_player() -> Self {
        Self {
            other_player: true,
            ..Self::default()
        }
    }

    /// Add Sam's draws (hidden) to `draws`: call whenever the puppets' part of the skinned pool is rebuilt.
    pub(crate) fn add(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        cache: &mut PuppetModelCache,
        draws: &mut PoolDraws,
    ) {
        self.shown = false;
        self.slot = None;
        self.waiting = false;
        self.built_with = self.wears.clone();
        match body_at(renderer, vfs, cache, self.model()) {
            BodyState::Ready => {}
            // T03-098: a character chosen after the level began is read by a thread; his body stays out of the picture
            // (it is hidden at first anyway) until the frame in which it is there ([`Self::arrived`]).
            BodyState::Building => {
                self.waiting = true;
                return;
            }
            BodyState::Failed => {
                if self.look.is_some() {
                    tracing::warn!(look = %self.look_id, "the character's model cannot be drawn: Sam instead");
                    self.look = None;
                    self.forget_pose();
                    load_body(renderer, vfs, cache, PLAYER_MODEL);
                }
            }
        }
        let Some(Some(model)) = cache.models.get(self.model()) else {
            return;
        };
        let first = draws.draws.len();
        self.slot = Some(draws.push_model(model, hidden()));
        if let Some(looks) = cache.power_ups() {
            looks.dress_draws(&self.wears, &mut draws.draws[first..]);
        }
    }

    /// Follow the weapons in his hands (right, left) every frame, so that a weapon taken while the view is behind
    /// him is drawn with its clip and the others are simply there.
    fn follow_hands(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        cache: &mut PuppetModelCache,
        (right, left): (Option<u16>, Option<u16>),
        busy: bool,
        behind: bool,
    ) {
        if self.tools_for != Some((right, left, busy)) {
            self.take_in_hands(vfs, cache, (right, left), busy, behind);
        }
        // Their models are read only once he is drawn (T03-047): in first person nothing shows them, and reading
        // them held the frame of a switch.
        if behind {
            let paths: Vec<String> = self.hands.iter().flatten().cloned().collect();
            let start = std::time::Instant::now();
            cache.load_tools(renderer, vfs, &paths);
            let ms = start.elapsed().as_millis();
            if ms >= SLOW_READ_MS {
                tracing::info!(?paths, ms, "a weapon in his hands was read in play");
            }
        }
    }

    /// The weapons in his hands have changed: find their tools and give them to his animation.
    fn take_in_hands(
        &mut self,
        vfs: &dyn Vfs,
        cache: &mut PuppetModelCache,
        (right, left): (Option<u16>, Option<u16>),
        busy: bool,
        behind: bool,
    ) {
        let first = self.tools_for.is_none();
        self.tools_for = Some((right, left, busy));
        // A weapon's right-hand tool in the right hand, its left-hand tool in the left.
        let [right, left] = [(right, 0), (left, 1)]
            .map(|(weapon, hand)| cache.players.tools(vfs, weapon?)[hand].clone());
        self.hands = [&right, &left].map(|tool| Some(tool.as_ref()?.path.clone()));
        // The weapons are put away while the hands carry a prop.
        let held: Vec<DrawnTool> = [right, left]
            .into_iter()
            .flatten()
            .filter(|_| !busy)
            .collect();
        if let Some(a) = self.animation.as_mut() {
            a.hold(&held, first || !behind);
        }
    }

    /// Place and pose Sam for this frame, or hide him when the view is not behind him. `hands` are the weapons in
    /// his right and left hands; `time` is the animation clock.
    ///
    /// # Errors
    /// When the renderer refuses a matrix or a palette.
    pub(crate) fn update(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        cache: &mut PuppetModelCache,
        session: &PlaySession,
        hands: (Option<u16>, Option<u16>),
        time: f64,
    ) -> Result<(), String> {
        let dt = self.clock.map_or(0.0, |c| (time - c).max(0.0) as f32);
        self.clock = Some(time);
        let Some((first, parts)) = self.slot else {
            return Ok(());
        };
        if !self.looked {
            self.looked = true;
            self.animation = cache.players.animation(vfs, self.model());
        }
        let alive = session.vitals().is_alive();
        if self.other_player {
            self.dead_for = if alive { 0.0 } else { self.dead_for + dt };
        }
        // T08-065, T09-783: another player's dead body falls as a puppet's does, with the clip of his
        // model for the way the blow came, and stays until the respawn. **Stand-in:** he lies as the
        // clip leaves him, where the original's body goes limp on the way and rolls with the ground.
        let behind = self.other_player || session.shows_own_body();
        // A dead body has dropped its weapons.
        let hands = if self.other_player && !alive {
            (None, None)
        } else {
            hands
        };
        self.follow_hands(renderer, vfs, cache, hands, session.hands_busy(), behind);
        if !behind {
            self.pending.clear();
            self.shown_pose.clear();
            self.fading = None;
            if self.shown {
                for i in 0..parts {
                    renderer
                        .set_skinned_transform(first + i, hidden())
                        .map_err(|e| e.to_string())?;
                }
                self.shown = false;
            }
            return Ok(());
        }
        let Some(Some(model)) = cache.models.get(self.model()) else {
            return Ok(());
        };
        let held: Vec<String> = if session.hands_busy() {
            Vec::new()
        } else {
            self.hands
                .iter()
                .flatten()
                .map(|t| third_person::tool_id(t))
                .collect()
        };
        let skinned = &model.skinned;
        let index = |name: &str| {
            skinned
                .animations
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(name))
        };
        let (shown_pose, shown_clips, fading) =
            (&self.shown_pose, self.shown_clips, &mut self.fading);
        let mut clips = (None, None);
        let mut lerp = 0.0;
        let motion = session.body_motion(held);
        let pose = self.animation.as_mut().and_then(|a| {
            a.update(&motion, dt);
            lerp = a.lerp();
            let (name, at) = a.clip()?;
            let legs = index(name)?;
            clips.0 = Some(legs as u32);
            let player = AnimationPlayer::once(legs as u32, 0.0);
            let mut pose = base_pose(skinned, &player, at);
            if let Some((name, at)) = a.body_clip()
                && let Some(i) = index(name)
            {
                clips.1 = Some(i as u32);
                lay_over(&mut pose, skinned, i, at, true, 1.0);
            }
            for (name, at, weight) in a.actions() {
                if let Some(i) = index(name) {
                    lay_over(&mut pose, skinned, i, at, false, weight);
                }
            }
            Some(pose)
        });
        // T09-226: a change of the legs' or the override's clip is cross-faded from the pose shown just before.
        let changed = clips != shown_clips;
        let pose = pose.map(|pose| cross_fade(fading, shown_pose, pose, changed, dt, lerp));
        self.shown_clips = clips;
        self.shown_pose = pose.clone().unwrap_or_default();
        self.palette = match pose {
            Some(pose) => skinned.skeleton.model_transforms(&pose).unwrap_or_default(),
            None => skinned.palette_of(&skinned.default_player(), time as f32),
        };
        let (feet, yaw) = session.body_placement();
        let falls = self.animation.as_ref().is_some_and(BodyAnimation::falls);
        let at = if self.other_player && !falls {
            fallen_transform(feet, yaw, self.dead_for)
        } else {
            Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), feet)
        };
        let at = match &self.animation {
            Some(body)
                if self.other_player
                    && falls
                    && motion.pose != pose::SWIM
                    && motion.pose != pose::DIVE =>
            {
                let corpse = self
                    .corpse
                    .get_or_insert_with(|| PlayerCorpse::new(at, motion.velocity));
                let stretch = self.look.as_ref().map_or(1.0, |l| l.stretch);
                session.step_player_corpse(corpse, body, stretch, dt)
            }
            _ => {
                self.corpse = None;
                at
            }
        };
        self.transform = self.sized(at);
        let palette: Arc<[Mat4]> = self.palette.as_slice().into();
        for i in 0..parts {
            renderer
                .set_skinned_transform(first + i, self.transform)
                .map_err(|e| e.to_string())?;
            renderer
                .set_bone_palette_shared(first + i, &palette)
                .map_err(|e| e.to_string())?;
        }
        self.shown = true;
        Ok(())
    }

    /// What his shadow is made of while his body is seen (T04-011): his model's box, his place, and the skinned
    /// instances and bones of his pose.
    pub(crate) fn shadow(&self, cache: &PuppetModelCache) -> Option<(Aabb, Mat4, Pose)> {
        let seen = self.shown && !self.shadowless;
        let (first, parts) = self.slot.filter(|_| seen)?;
        let model = cache.models.get(self.model())?.as_ref()?;
        let bounds = model.bounds?;
        let skeleton = &model.skinned.skeleton;
        let points = crate::combat_particles::bone_points(self.transform, skeleton, &self.palette);
        (points.len() > 1).then(|| (bounds, self.transform, (first..first + parts, points)))
    }

    /// The clips the body plays (tests).
    #[cfg(test)]
    pub(crate) fn animation(&self) -> Option<&BodyAnimation> {
        self.animation.as_ref()
    }

    /// Where the tool at `path` is in the world this frame, at the size it has grown to, and how it looks; `None`
    /// while it shows nothing.
    fn tool_world<'a>(
        &self,
        cache: &'a PuppetModelCache,
        path: &str,
    ) -> Option<(Mat4, &'a ToolLook)> {
        let Some(Some(model)) = cache.models.get(self.model()) else {
            return None;
        };
        let look = cache.tools.get(&path.to_ascii_lowercase())?.as_ref()?;
        let size = self.animation.as_ref().map_or(1.0, |a| a.tool_size(path));
        if size <= 0.0 {
            return None;
        }
        let (bone, offset) = tool_place(&model.skinned, look)?;
        let offset = offset * Mat4::from_scale(Vec3::splat(look.stretch * size)) * look.local;
        let world = attachment_transform(self.transform, &self.palette, bone, offset)?;
        Some((world, look))
    }

    /// The weapons in Sam's hands as world batches, posed as he was at the last [`Self::update`]; none while he is
    /// not drawn or his hands carry something else.
    pub(crate) fn tool_batches(
        &self,
        cache: &PuppetModelCache,
        hands_busy: bool,
    ) -> Vec<WorldBatch> {
        let mut batches = Vec::new();
        if !self.shown || hands_busy {
            return batches;
        }
        // T09-218: with the tools being put away, which the hands no longer name.
        let shown: Vec<&str> = match &self.animation {
            Some(a) => a.shown_tools().collect(),
            None => self.hands.iter().flatten().map(String::as_str).collect(),
        };
        for path in shown {
            let Some((world, look)) = self.tool_world(cache, path) else {
                continue;
            };
            for part in look.parts.iter() {
                let mut passes = part.passes.clone();
                if let Some(looks) = cache.power_ups() {
                    looks.dress(&self.wears, &mut passes);
                }
                batches.push(WorldBatch {
                    mesh: part.mesh,
                    texture: part.texture,
                    tint: part.tint,
                    alpha_cutoff: part.alpha_cutoff,
                    instances: vec![world],
                    lightmap: None,
                    shade: part.shade.clone(),
                    passes,
                });
            }
        }
        batches
    }

    /// An animation term of his own body asked for (T09-317: the grab and the throw of a prop): its clip
    /// plays once over everything, if the model has it.
    pub(crate) fn play_term(&mut self, term: &str) {
        if let Some(a) = self.animation.as_mut() {
            a.play_term(term);
        }
    }

    /// The weapon in the left hand (`left`) or the right fired at `time`: `flashes` are its view model's flash
    /// events (seconds after the shot, slot name; `crate::muzzle::WeaponShots::flash_slots`). Ignored while he is
    /// not drawn.
    pub(crate) fn fired(&mut self, left: bool, flashes: Vec<(f32, String)>, time: f32) {
        if !self.shown {
            return;
        }
        self.pending
            .extend(flashes.into_iter().map(|(delay, slot)| PendingFlash {
                due: time + delay,
                left,
                slot,
            }));
    }

    /// Another player's weapon was fired at `time` (T08-048, from the replicated `WeaponFired` event): its
    /// muzzle flashes, on the right-hand weapon's `Muzzle` slot, at most once per [`REMOTE_FLASH_GAP`]. Ignored
    /// while the body is not drawn.
    pub(crate) fn remote_fired(&mut self, time: f32) {
        if !self.shown || !remote_flash_due(self.last_remote_flash, time) {
            return;
        }
        self.last_remote_flash = Some(time);
        // A dual weapon holds a tool in the left hand too: its shots flash the two hands in turn.
        let left = self.hand_flash_left();
        self.fired(left, vec![(0.0, "Muzzle".to_string())], time);
    }

    /// The hand the next remote flash is on: alternates between the hands when both hold a weapon.
    fn hand_flash_left(&mut self) -> bool {
        if self.hands[1].is_none() {
            self.next_flash_left = false;
            return false;
        }
        let left = self.next_flash_left;
        self.next_flash_left = !left;
        left
    }

    /// The flashes due by `time` on the weapons in his hands (module docs, "Muzzle flashes"), as world-space blended
    /// triangles for this frame only.
    pub(crate) fn flash_glow(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        cache: &mut PuppetModelCache,
        time: f32,
    ) -> Vec<GlowRun> {
        let (due, waiting): (Vec<PendingFlash>, Vec<PendingFlash>) =
            std::mem::take(&mut self.pending)
                .into_iter()
                .partition(|p| p.due <= time);
        self.pending = waiting;
        let mut runs = Vec::new();
        if !self.shown {
            return runs;
        }
        for flash in due {
            let Some(path) = self.hands[usize::from(flash.left)].clone() else {
                continue;
            };
            let Some((world, _)) = self.tool_world(cache, &path) else {
                continue;
            };
            let Some(slot) = cache
                .flashes(vfs, &path)
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(&flash.slot))
            else {
                continue;
            };
            self.rolls += 1;
            let roll = crate::muzzle::angle(self.rolls);
            let place =
                world * slot.place * Mat4::from_rotation_z(roll) * Mat4::from_scale(slot.scale);
            let flare = &slot.flare;
            let vertices = flare
                .corners
                .iter()
                .map(|c| ParticleVertex {
                    position: place.transform_point3(c.position).to_array(),
                    uv: c.uv,
                    color: flare.color,
                })
                .collect();
            let (blend, texture) = (flare.blend, flare.texture.clone());
            let texture = texture.and_then(|t| cache.players.picture(renderer, vfs, &t));
            runs.push(GlowRun {
                tiled: false,
                texture,
                blend,
                vertices,
            });
        }
        runs
    }
}

#[path = "puppet_player_ride.rs"]
mod ride;

#[path = "puppet_player_beam.rs"]
mod beam;

#[cfg(test)]
mod fade_tests {
    use super::*;

    fn at(x: f32) -> Vec<BoneTransform> {
        vec![BoneTransform {
            rotation: Quat::IDENTITY,
            translation: Vec3::new(x, 0.0, 0.0),
        }]
    }

    #[test]
    fn a_clip_change_fades_from_the_pose_shown_over_the_lerp_time() {
        let mut fading = None;
        // No change: the pose is shown as it is.
        let same = cross_fade(&mut fading, &at(0.0), at(4.0), false, 0.1, 0.2);
        assert_eq!(same[0].translation.x, 4.0);
        // A change starts from the old pose, and half of the lerp time later it is half way.
        let first = cross_fade(&mut fading, &at(0.0), at(4.0), true, 0.0, 0.2);
        assert_eq!(first[0].translation.x, 0.0);
        let half = cross_fade(&mut fading, &at(0.0), at(4.0), false, 0.1, 0.2);
        assert!((half[0].translation.x - 2.0).abs() < 1e-4);
        let done = cross_fade(&mut fading, &at(0.0), at(4.0), false, 0.15, 0.2);
        assert_eq!(done[0].translation.x, 4.0);
        assert!(fading.is_none());
    }

    #[test]
    fn nothing_fades_without_a_lerp_time_or_a_pose_before() {
        let mut fading = None;
        let cut = cross_fade(&mut fading, &at(0.0), at(4.0), true, 0.0, 0.0);
        assert_eq!(cut[0].translation.x, 4.0);
        let first = cross_fade(&mut fading, &[], at(4.0), true, 0.0, 0.2);
        assert_eq!(first[0].translation.x, 4.0);
    }
}

#[cfg(test)]
mod remote_flash_tests {
    use super::*;

    #[test]
    fn a_first_flash_is_due_and_a_flood_is_cut() {
        assert!(remote_flash_due(None, 1.0));
        assert!(!remote_flash_due(Some(1.0), 1.0 + REMOTE_FLASH_GAP * 0.5));
        assert!(remote_flash_due(Some(1.0), 1.0 + REMOTE_FLASH_GAP));
    }

    #[test]
    fn a_clock_that_went_back_flashes_again() {
        assert!(remote_flash_due(Some(5.0), 1.0));
    }

    #[test]
    fn dual_weapon_flashes_alternate_between_the_hands() {
        let mut body = PlayerBody::for_other_player();
        body.shown = true;
        body.hands = [Some("a.ctl".into()), Some("b.ctl".into())];
        body.remote_fired(1.0);
        body.remote_fired(2.0);
        body.remote_fired(3.0);
        let hands: Vec<bool> = body.pending.iter().map(|p| p.left).collect();
        assert_eq!(hands, [false, true, false]);
        let mut single = PlayerBody::for_other_player();
        single.shown = true;
        single.hands = [Some("a.ctl".into()), None];
        single.remote_fired(1.0);
        single.remote_fired(2.0);
        assert!(single.pending.iter().all(|p| !p.left));
    }

    #[test]
    fn a_dead_body_falls_back_first_and_stays_down() {
        let feet = Vec3::new(1.0, 2.0, 3.0);
        // Alive: the usual standing transform.
        assert!(fallen_transform(feet, 0.7, 0.0).abs_diff_eq(
            Mat4::from_rotation_translation(Quat::from_rotation_y(0.7), feet),
            1e-5
        ));
        // Long dead: the body's up axis lies along its back (yaw 0: +Z), a little above the feet.
        let lying = fallen_transform(feet, 0.0, 10.0);
        let up = lying.transform_vector3(Vec3::Y);
        assert!(up.abs_diff_eq(Vec3::Z, 1e-5), "{up}");
        assert!((lying.w_axis.y - (feet.y + LIE_LIFT)).abs() < 1e-5);
        // It does not fall at once, and does not move once down.
        assert!(fall_progress(0.1) < 0.1);
        assert_eq!(fall_progress(FALL_SECONDS), fall_progress(99.0));
    }

    #[test]
    fn a_hidden_body_casts_no_shadow() {
        let body = PlayerBody {
            slot: Some((0, 1)),
            shown: false,
            ..PlayerBody::default()
        };
        assert!(body.shadow(&PuppetModelCache::new()).is_none());
    }

    #[test]
    fn a_body_goes_on_when_the_enemies_change_and_goes_with_its_player() {
        let mut bodies = BTreeMap::new();
        keep_seats(&mut bodies, &[1, 2]);
        assert!(bodies.values().all(|b| b.other_player));
        bodies.get_mut(&1).unwrap().dead_for = 3.0;
        // An enemy died: everybody is still there.
        keep_seats(&mut bodies, &[1, 2]);
        assert_eq!(bodies[&1].dead_for, 3.0, "it does not fall over again");
        keep_seats(&mut bodies, &[2, 3]);
        assert_eq!(bodies.keys().copied().collect::<Vec<_>>(), [2, 3]);
        keep_seats(&mut bodies, &[1, 2, 3]);
        assert_eq!(bodies[&1].dead_for, 0.0, "somebody else's");
    }

    #[test]
    fn a_hidden_body_queues_nothing() {
        let mut body = PlayerBody::for_other_player();
        body.remote_fired(1.0);
        assert!(body.pending.is_empty());
        assert!(body.last_remote_flash.is_none());
    }

    #[test]
    fn a_shown_body_queues_one_flash_per_gap() {
        let mut body = PlayerBody::for_other_player();
        body.shown = true;
        body.remote_fired(1.0);
        body.remote_fired(1.01);
        assert_eq!(body.pending.len(), 1);
        body.remote_fired(1.0 + REMOTE_FLASH_GAP);
        assert_eq!(body.pending.len(), 2);
    }
}

#[cfg(test)]
mod held_tests {
    use super::*;

    /// T03-098: the body of a character chosen after the level began is built by a thread: the frame that asks for it gets
    /// nothing to wait for, a frame after it is built shows it, and it is the same body as one read in the frame itself.
    #[test]
    fn a_character_chosen_in_play_is_read_by_a_thread() {
        let dir = ss2_testkit::require_game_data!();
        let _guard = crate::test_frames::gpu_guard();
        let Ok(mut renderer) = Renderer::new_offscreen((64, 64)) else {
            return;
        };
        let vfs = Arc::new(ss2_vfs::mount_install(&dir).unwrap());
        let look = player_look::all(vfs.as_ref())
            .into_iter()
            .find(|l| !l.id.is_empty())
            .expect("the install has characters");
        let mut cache = PuppetModelCache::new();
        cache.read_in_background(vfs.clone());
        let mut body = PlayerBody::for_other_player();
        body.wear(vfs.as_ref(), &look.id);
        let mut draws = PoolDraws::after(0);
        let started = std::time::Instant::now();
        body.add(&mut renderer, vfs.as_ref(), &mut cache, &mut draws);
        let asked = started.elapsed();
        assert!(
            draws.added().is_empty() && body.slot.is_none(),
            "not there yet"
        );
        assert!(
            asked < std::time::Duration::from_millis(30),
            "the frame did not wait: {asked:?}"
        );
        let waited = std::time::Instant::now();
        while !body.arrived(&cache) {
            assert!(waited.elapsed().as_secs() < 60, "never arrived");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let shown = std::time::Instant::now();
        body.add(&mut renderer, vfs.as_ref(), &mut cache, &mut draws);
        eprintln!(
            "{}: asked in {asked:?}, shown in {:?}",
            look.id,
            shown.elapsed()
        );
        assert!(!draws.added().is_empty() && body.slot.is_some());
        assert!(!body.arrived(&cache), "nothing is waited for any more");
        // The animation came with it: showing him reads nothing more.
        assert!(cache.players.animations.contains_key(&look.model));
    }

    /// T03-046: the two hands' tools of a weapon name one model: it is read once and shared, and its flashes come from
    /// the same reading.
    #[test]
    fn a_weapon_s_model_is_read_once_for_both_hands_and_its_flashes() {
        const UZI: u16 = 4;
        let dir = ss2_testkit::require_game_data!();
        let _guard = crate::test_frames::gpu_guard();
        let Ok(mut renderer) = Renderer::new_offscreen((64, 64)) else {
            return;
        };
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let mut cache = PuppetModelCache::new();
        preload_held(&mut renderer, &vfs, &mut cache, UZI);
        assert_eq!(cache.tool_models.len(), 1);
        let (right, left) = third_person::weapon_tools(&vfs, UZI);
        let tools = [right.unwrap(), left.unwrap()];
        let [a, b] = tools.each_ref().map(|t| {
            let look = cache.tools[&t.to_ascii_lowercase()].as_ref().unwrap();
            look.parts.clone()
        });
        assert!(!a.is_empty() && Arc::ptr_eq(&a, &b));
        for tool in &tools {
            // The same slots as when the model is read for them alone.
            let alone = read_flash_slots(&vfs, tool, &BTreeMap::new()).unwrap();
            let shared = cache.flashes(&vfs, tool);
            assert_eq!(alone.len(), shared.len());
            for (x, y) in alone.iter().zip(shared) {
                assert_eq!((&x.name, x.place), (&y.name, y.place));
            }
        }
    }
}

#[cfg(test)]
mod guarded_read_tests {
    use super::*;

    /// A file system whose every read panics.
    struct Panicking;

    impl Vfs for Panicking {
        fn stat(&self, _: &ss2_vfs::VfsPath) -> ss2_core::Result<ss2_vfs::Stat> {
            panic!("the reader fell over")
        }
        fn open(&self, _: &ss2_vfs::VfsPath) -> ss2_core::Result<Box<dyn ss2_vfs::ReadSeek>> {
            panic!("the reader fell over")
        }
        fn list(&self, _: &ss2_vfs::VfsPath) -> ss2_core::Result<Vec<ss2_vfs::DirEntry>> {
            panic!("the reader fell over")
        }
        fn read(&self, _: &ss2_vfs::VfsPath) -> ss2_core::Result<Vec<u8>> {
            panic!("the reader fell over")
        }
    }

    /// T07-096: a body whose files make the reader panic is a body that cannot be drawn, not one that is "being read" for ever.
    #[test]
    fn a_body_whose_reading_panics_is_a_failed_body() {
        let (model, animation) = read_body_guarded(&Panicking, PLAYER_MODEL);
        assert!(model.is_none() && animation.is_none());
    }
}
