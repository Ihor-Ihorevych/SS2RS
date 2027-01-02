//! The player's view-model weapon (T04-049; `docs/re/weapon-view.md`, `docs/re/weapon-classes.md`,
//! `docs/re/weapon-pickups.md`): one weapon's first-person `.mdl`, loaded standalone (never placed in a `.wld`,
//! `ss2_world::load::load_standalone_model`), uploaded as a skinned mesh, posed with its idle animation every
//! frame and handed to the viewmodel pass ([`ss2_render::Renderer::set_viewmodel`], T04-030) at the weapon's own
//! field of view.
//!
//! **What this builds.** The weapon's static placement (`docs/re/weapon-view.md` section 3 point 1: the
//! rendering file's own position and angle, or its two-weapon triple while both hands hold one; the left hand's
//! weapon, model and hand mesh, is the same picture mirrored, T09-037) and field of view and near plane
//! (section 4). The model path and the placement
//! numbers both come from the weapon's own `.ep` files (`EntityParams/<Name>Weapon.ep`,
//! `EntityParams/<Name>WeaponRendering.ep`, `docs/re/weapon-pickups.md` section 1), read with
//! [`ss2_format_ep::EntityParams`] and picked out by position rather than by name
//! (`docs/re/weapon-classes.md` section 4.0's member-order rule: most of these members have no real name in the
//! data, only a position). The weapon index -> stem table, the path helper and the by-position reader are shared
//! with [`ss2_game::weapon_data`] (T09-034, which reads the same files' numeric members and the model's own
//! animations into the weapon state machine's timing data) rather than kept as two copies: `ss2-app` already
//! depends on `ss2-game`, and `ss2-game` depends on `ss2-format-ep`/`ss2-vfs` directly, so there is no cycle.
//!
//! **Which weapon is shown** (T09-036 onward): [`ss2_game::weapon_switch::PlayerWeapons`] — the real
//! owned-weapon set, current weapon and switch machinery, driven from `crate::app`'s own input (number keys and
//! the mouse wheel, `docs/DEV_TOOLS.md`-style app wiring, not a game rule) and stepped every frame — decides the
//! index; this module only turns *that* index into a GPU upload. The keys are [`crate::weapon_keys`]'s. The weapon a level starts with is its chapter's
//! ([`ss2_game::chapter_start`]); [`DEFAULT_WEAPON`] (the Colt) only for a level without one.
//!
//! **The Fire animation** (T09-036, module docs: "if that is simple"): [`load_weapon_viewmodel`] also finds the
//! first animation named "Fire..." (the same convention `ss2_game::weapon_data`'s own recoil-animation fallback
//! already reads), and [`WeaponViewModel::note_fired`] starts it playing once from the shot's own time; [`pose`]
//! falls back to the idle pose, with no stored mutation needed, once that one-shot animation's own length has
//! elapsed (a purely time-based check: whether to render the fire pose or the idle one this frame, not a stored
//! transition the caller must remember to make).
//!
//! **Walk bob, strafe lean and view damping (T09-008)** are applied here from
//! [`ss2_game::play::PlaySession::view`] (a [`ss2_game::player_view::PlayerView`], itself driven from the
//! walker's own movement each tick, `docs/re/weapon-view.md` section 3 points 2 and 3): [`pose`] takes it and
//! adds [`ss2_game::player_view::PlayerView::weapon_offset`] (scaled by this weapon's own `bwrp_fBobbingMul`,
//! [`WeaponView::bobbing_mul`]) to the static placement, in the weapon's own local frame.
//!
//! **What it plays** (T09-155, [`WeaponViewModel::set_state`]): its idle loop; `Activate` as it comes up and
//! the same backwards as it goes down; `Boring...` and `Reload` in those states; the grenade
//! launcher's `Wait...` while it charges; `Fire...` for a shot. The
//! saw's blades and the minigun's and beam gun's barrels turn with the spin-up. A weapon's hand is a further
//! mesh of the same model and is drawn with it. The idle loop, the bored clip, the reload and the put-down come in
//! over [`BLEND`] from the pose before them; a draw and a shot start at once (T09-188, [`Motion`]).
//!
//! **Charging** (T09-187): while the zap gun, the grenade launcher or the cannon charges, its model shakes and
//! is drawn back, and comes forward again in the recoil (`docs/re/weapon-view.md` section 2,
//! [`ss2_game::player_view::charge_recoil_offset`], [`WeaponViewModel::set_charge`]).

use std::collections::{BTreeMap, BTreeSet};

use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec2, Vec3};
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_format_mdl::SlotParent;
use ss2_game::beam_gun::BEAM_GUN;
use ss2_game::circular_saw::CIRCULAR_SAW;
use ss2_game::player_view::{ChargeRecoilParams, PlayerView, charge_recoil_offset};
use ss2_game::weapon_data::{nth_member, weapon_paths};
use ss2_game::weapon_state::{ChargeClock, WeaponState};
use ss2_render::{Renderer, SkinnedDraw, TextureHandle, ViewModel};
use ss2_render_api::scene_data::TextureData;
use ss2_render_api::skinning::{BoneTransform, SkeletonData, attachment_transform};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::StandaloneModel;
#[cfg(test)]
use ss2_world::load::{LoadOptions, load_standalone_model};
use ss2_world::scene::{AnimationPlayer, PlayMode, SkeletalAnimation, SkinnedModelData};

use crate::beam_view::BeamModel;
use crate::level_session::create_skinned_part_mesh;
use crate::muzzle::{ShotSlot, ViewModelSlots, WeaponShots};
use crate::puppet_render::model_draws;
use crate::weapon_slots::Slots;

/// The weapon of a level without a chapter (the test room): the Colt, one of the three default
/// weapons (`docs/re/weapon-pickups.md` section 2: circular saw, zap gun, Colt) and the only one of the three
/// that is a plain, one-handed, never-charging model.
pub(crate) const DEFAULT_WEAPON: u16 = 12;

/// The zap gun's weapon number.
const ZAP_GUN: u16 = 1;
/// The minigun's weapon number.
const MINIGUN: u16 = 5;

/// The beam gun's beam model (`bwp_pmcModel` of its parameter file); `None` (logged) when it cannot be read.
pub(crate) fn beam_model(vfs: &dyn Vfs) -> Option<BeamModel> {
    let path = ss2_game::beam_gun::load_beam_params(vfs, false)
        .ok()?
        .model?;
    match BeamModel::load(vfs, &path) {
        Ok(model) => Some(model),
        Err(e) => {
            tracing::warn!(error = %e, "the beam gun's beam is not drawn");
            None
        }
    }
}

/// A `Vector3f` member's three floats, in order (`docs/re/ep-schema.md` `Vector3f`: three `FLOAT` members, so it
/// decodes as an owned object of three numbers).
fn vec3_member(value: &ParamValue) -> Option<Vec3> {
    let obj = value.as_object()?;
    let mut floats = obj.members.iter().filter_map(|m| m.value.as_f64());
    Some(Vec3::new(
        floats.next()? as f32,
        floats.next()? as f32,
        floats.next()? as f32,
    ))
}

/// The weapon-view numbers this module draws with (`docs/re/weapon-view.md` section 3 point 1 and section 4):
/// the static placement (position, and the heading/pitch angle in degrees — the file's own bank is always 0),
/// the bobbing multiplier (T09-008: `ss2_game::player_view::PlayerView::weapon_offset`'s own `bobbing_mul`
/// argument) and the field of view at 4:3 and near plane [`ViewModel`] needs.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WeaponView {
    position: Vec3,
    /// Heading then pitch, degrees (`docs/re/weapon-view.md` section 3 point 1: "angle (3 floats, degrees: the
    /// first two are the turns, the third is 0 in all files)"; which of the two is heading and which is pitch is
    /// not pinned down by that wording, so this reads them in that order as a plain, documented assumption).
    heading_pitch_deg: (f32, f32),
    fov_x_at_4_3: f32,
    /// `bwrp_vPositionDoubleWeapon`, `bwrp_vAngleDoubleWeapon` and `bwrp_fFOVDoubleWeapon`: the same three
    /// while both hands hold a weapon.
    double_position: Vec3,
    double_heading_pitch_deg: (f32, f32),
    double_fov_x_at_4_3: f32,
    /// `bwrp_fBobbingMul` (`docs/re/weapon-view.md` section 1): this weapon's own walk-bob scale, T09-008.
    bobbing_mul: f32,
    near: f32,
    /// `bwp_fSpinSpeed`, degrees per second.
    spin_speed_deg: f32,
    /// `bwp_fOffsetX`, `bwp_fOffsetY`, `bwp_fFrequencyX`, `bwp_fFrequencyY`, `bwp_fOffsetZ`,
    /// `bwp_fOffsetZExponent` and `bwp_fChargingTime`: read by the charging weapons only.
    charge: ChargeNumbers,
}

/// The weapon file's numbers of the charge displacement.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ChargeNumbers {
    offset: Vec2,
    offset_z: f32,
    frequency: Vec2,
    offset_z_exponent: f32,
    charging_time: f32,
}

impl ChargeNumbers {
    /// Where the model is moved to, in its own frame.
    fn displacement(&self, clock: Option<ChargeClock>) -> Vec3 {
        let Some(clock) = clock else {
            return Vec3::ZERO;
        };
        if self.charging_time <= 0.0 || clock.recoil_duration <= 0.0 {
            return Vec3::ZERO;
        }
        charge_recoil_offset(
            clock.since_start,
            clock.charging,
            &ChargeRecoilParams {
                charging_time: self.charging_time,
                recoil_time: clock.recoil_duration,
                offset: self.offset,
                offset_z: self.offset_z,
                frequency: self.frequency,
                offset_z_exponent: self.offset_z_exponent,
            },
        )
    }
}

impl WeaponView {
    /// The placement matrix in the viewmodel pass's own camera space (`ss2_render::viewmodel` module docs):
    /// the static placement, then `offset` (T09-008: [`ss2_game::player_view::PlayerView::weapon_offset`], the
    /// walk bob and the view-damping spring's own share of the weapon's height) in the weapon's own local frame
    /// — the rightmost, most local factor, exactly the order `docs/re/weapon-view.md` section 3 reads from
    /// `GetWeaponAbsPlacement`. The charge displacement is added to `offset` by the callers.
    ///
    /// `two`: both hands hold a weapon. `left`: this is the left hand's, mirrored in X (the offset is not: both
    /// weapons bob the same way).
    fn transform(&self, offset: Vec3, two: bool, left: bool) -> Mat4 {
        let (position, (heading, pitch)) = if two {
            (self.double_position, self.double_heading_pitch_deg)
        } else {
            (self.position, self.heading_pitch_deg)
        };
        let rotation =
            Quat::from_rotation_y(heading.to_radians()) * Quat::from_rotation_x(pitch.to_radians());
        let placement = Mat4::from_rotation_translation(rotation, position);
        if left {
            Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0))
                * placement
                * Mat4::from_translation(Vec3::new(-offset.x, offset.y, offset.z))
        } else {
            placement * Mat4::from_translation(offset)
        }
    }

    fn fov(&self, two: bool) -> f32 {
        if two {
            self.double_fov_x_at_4_3
        } else {
            self.fov_x_at_4_3
        }
    }
}

/// Read weapon `index`'s first-person model path and view numbers from its two `.ep` files.
///
/// # Errors
/// When either file cannot be found, read or parsed, or a needed member is missing or not the shape expected.
fn read_weapon_view(vfs: &dyn Vfs, index: u16) -> Result<(String, WeaponView), String> {
    let (params_path, rendering_path) = weapon_paths(index)
        .ok_or_else(|| format!("weapon index {index} has no parameter files"))?;
    let read_ep = |path: &VfsPath| -> Result<EntityParams, String> {
        let bytes = vfs
            .read(path)
            .map_err(|e| format!("{}: {e}", path.as_str()))?;
        EntityParams::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.as_str()))
    };
    let params = read_ep(&params_path)?;
    let rendering = read_ep(&rendering_path)?;
    let model = nth_member(&params.root, "SBaseWeaponParams", 0)
        .and_then(ParamValue::as_file)
        .ok_or_else(|| format!("{}: no first-person model", params_path.as_str()))?
        .to_string();
    let position = nth_member(&rendering.root, "SBaseWeaponRenderingParams", 0)
        .and_then(vec3_member)
        .ok_or_else(|| format!("{}: no position", rendering_path.as_str()))?;
    let angle = nth_member(&rendering.root, "SBaseWeaponRenderingParams", 1)
        .and_then(vec3_member)
        .ok_or_else(|| format!("{}: no angle", rendering_path.as_str()))?;
    let fov_x_at_4_3 = nth_member(&rendering.root, "SBaseWeaponRenderingParams", 2)
        .and_then(ParamValue::as_f64)
        .ok_or_else(|| format!("{}: no field of view", rendering_path.as_str()))?
        as f32;
    let bobbing_mul = nth_member(&rendering.root, "SBaseWeaponRenderingParams", 3)
        .and_then(ParamValue::as_f64)
        .ok_or_else(|| format!("{}: no bobbing multiplier", rendering_path.as_str()))?
        as f32;
    let double_position = nth_member(&rendering.root, "SBaseWeaponRenderingParams", 4)
        .and_then(vec3_member)
        .unwrap_or(position);
    let double_angle = nth_member(&rendering.root, "SBaseWeaponRenderingParams", 5)
        .and_then(vec3_member)
        .unwrap_or(angle);
    let double_fov = nth_member(&rendering.root, "SBaseWeaponRenderingParams", 6)
        .and_then(ParamValue::as_f64)
        .map_or(fov_x_at_4_3, |v| v as f32);
    let near = nth_member(&rendering.root, "SBaseWeaponRenderingParams", 7)
        .and_then(ParamValue::as_f64)
        .ok_or_else(|| format!("{}: no near plane", rendering_path.as_str()))?
        as f32;
    let num = |pos| {
        nth_member(&params.root, "SBaseWeaponParams", pos)
            .and_then(ParamValue::as_f64)
            .unwrap_or(0.0) as f32
    };
    let charge = ChargeNumbers {
        charging_time: num(4),
        offset: Vec2::new(num(9), num(10)),
        offset_z: num(11),
        frequency: Vec2::new(num(12), num(13)),
        offset_z_exponent: num(14),
    };
    Ok((
        model,
        WeaponView {
            spin_speed_deg: num(20),
            charge,
            position,
            heading_pitch_deg: (angle.x, angle.y),
            fov_x_at_4_3,
            double_position,
            double_heading_pitch_deg: (double_angle.x, double_angle.y),
            double_fov_x_at_4_3: double_fov,
            bobbing_mul,
            near,
        },
    ))
}

/// One weapon's view-model on the GPU (T04-049): its skinned model (posed every frame from its idle animation
/// player with [`pose`]), the meshes and textures [`load_weapon_viewmodel`] uploaded for it, and the placement
/// and field-of-view numbers [`ViewModel`] needs.
#[derive(Clone)]
pub(crate) struct WeaponViewModel {
    skinned: SkinnedModelData,
    /// What draws it, still to be placed and posed.
    draws: Vec<SkinnedDraw>,
    view: WeaponView,
    motion: Motion,
    /// The first animation named "Fire..." (`ss2_game::weapon_data`'s own recoil-animation
    /// fallback convention), with its own length; `None` when the model names none (module docs:
    /// [`note_fired`](WeaponViewModel::note_fired) is then a no-op and [`pose`] always shows the
    /// idle pose).
    fire: Option<u32>,
    /// The zap gun's second fire clip (`Fire02`): its shots pick one of the two at random
    /// (`CZapGunWeaponEntity::GetRecoilAnim`, T09-480).
    fire_second: Option<u32>,
    /// Shots so far, for the zap gun's pick of a clip.
    shot_count: u32,
    /// What a shot shows at the muzzle (T04-050, [`crate::muzzle`]).
    shots: WeaponShots,
    /// How far the charge has moved the model ([`WeaponViewModel::set_charge`]).
    displacement: Vec3,
    /// The weapon's state when last told ([`WeaponViewModel::set_state`]).
    state: Option<WeaponState>,
    spin: Spin,
    /// The plasma rifle's ampules (T09-803).
    ampules: Option<crate::ampules::Ampules>,
    /// What sits in the model's slots: the launchers' displays, the grenade, the bomb's flame (T09-890).
    slots: Slots,
    /// The left hand's weapon.
    left: bool,
    /// Both hands hold a weapon ([`WeaponViewModel::set_hands`]).
    two: bool,
    /// Widens or narrows this weapon so that it looks as with its own field of view in a pass drawn with
    /// another's.
    squeeze: f32,
}

/// How long a clip that is blended in takes, seconds.
const BLEND: f32 = 0.2;

/// What the weapon's model plays.
#[derive(Clone)]
struct Motion {
    player: AnimationPlayer,
    /// How many times as long as its own length the clip of the last shot plays: the shot's recoil duration over the
    /// clip's length (`DoRecoil`, T09-480). 1 for every other clip.
    stretch: f32,
    /// `player` runs from its end to its start (the put-down).
    backwards: bool,
    /// The pose the clip comes in from over [`BLEND`], and since when.
    from: Option<(Vec<BoneTransform>, f32)>,
}

/// `from` moved `t` (0 to 1) of the way to `to`, bone by bone.
fn mix(from: &[BoneTransform], to: &mut [BoneTransform], t: f32) {
    for (to, from) in to.iter_mut().zip(from) {
        to.rotation = from.rotation.slerp(to.rotation, t);
        to.translation = from.translation.lerp(to.translation, t);
    }
}

impl Motion {
    /// `player` from its start, at once.
    fn new(player: AnimationPlayer) -> Self {
        Self {
            player,
            stretch: 1.0,
            backwards: false,
            from: None,
        }
    }

    /// The clips behind the weapon at `time` since this motion began, for what they show and hide ([`crate::weapon_slots`]):
    /// each one's number, how far into it the weapon is at the clip's own speed, and its length. None that runs backwards.
    fn played(
        &self,
        clips: &[SkeletalAnimation],
        idle: AnimationPlayer,
        time: f32,
    ) -> Vec<(usize, f32, f32)> {
        let clip = self.player.animation as usize;
        let Some(length) = clips.get(clip).map(|c| c.duration) else {
            return Vec::new();
        };
        if self.backwards {
            return Vec::new();
        }
        let since = time - self.player.start;
        match self.player.mode {
            PlayMode::Loop => vec![(clip, since, length)],
            PlayMode::Once => {
                let since = since / self.stretch;
                if since < length {
                    return vec![(clip, since, length)];
                }
                let next = idle.animation as usize;
                let idle_length = clips.get(next).map_or(0.0, |c| c.duration);
                let resting = (since - length) * self.stretch;
                // Over: all of it has been, and the idle clip plays since.
                vec![(clip, f32::INFINITY, length), (next, resting, idle_length)]
            }
        }
    }

    /// The parent-relative pose at `time`. A clip played once gives way to `idle` when it is over: the idle clip
    /// starts then and comes in over [`BLEND`].
    fn pose(
        &self,
        skeleton: &SkeletonData,
        clips: &[SkeletalAnimation],
        idle: AnimationPlayer,
        time: f32,
    ) -> Vec<BoneTransform> {
        let play = |player: AnimationPlayer, time: f32| {
            let Some(clip) = clips.get(player.animation as usize) else {
                return skeleton.rest_pose();
            };
            let since = time - player.start;
            match player.mode {
                _ if self.backwards => clip.local_pose_once(skeleton, clip.duration - since),
                PlayMode::Once => clip.local_pose_once(skeleton, since / self.stretch),
                PlayMode::Loop => clip.local_pose(skeleton, since),
            }
        };
        let end = clips
            .get(self.player.animation as usize)
            .filter(|_| !self.backwards && self.player.mode == PlayMode::Once)
            .map(|clip| self.player.start + clip.duration * self.stretch)
            .filter(|end| time >= *end);
        let (mut pose, from) = if let Some(end) = end {
            let mut idle = idle;
            if idle.mode == PlayMode::Loop {
                idle.start = end;
            }
            let last = (time - end < BLEND).then(|| (play(self.player, end), end));
            (play(idle, time), last)
        } else {
            (play(self.player, time), self.from.clone())
        };
        if let Some((from, since)) = from {
            let t = (time - since) / BLEND;
            if (0.0..1.0).contains(&t) {
                mix(&from, &mut pose, t);
            }
        }
        pose
    }
}

/// The turning parts of a spinning weapon.
#[derive(Clone, Default)]
struct Spin {
    /// Each part's bone and how many times as fast as the first it turns.
    bones: Vec<(usize, f32)>,
    /// Full speed, radians per second (`bwp_fSpinSpeed`).
    speed: f32,
    angle: f32,
    /// When the angle was last moved on.
    time: f32,
}

impl Spin {
    /// `ratio` of full speed at `time`. At full speed the original gives the part a new random angle
    /// every step.
    fn turn(&mut self, ratio: f32, time: f32) {
        let dt = (time - self.time).clamp(0.0, 0.1);
        self.time = time;
        if self.bones.is_empty() || dt == 0.0 {
            return;
        }
        self.angle = if ratio >= 1.0 {
            // The fraction of a large multiple of the time: no state, a different angle each frame.
            // In `f64`: in `f32` the product has no fraction left after 18 minutes (T09-922).
            (f64::from(time) * 7919.0).fract() as f32 * std::f32::consts::TAU
        } else {
            (self.angle + ratio.max(0.0) * self.speed * dt) % std::f32::consts::TAU
        };
    }
}

/// The bones of weapon `index`'s turning parts and their speeds (`CreatePartMover`).
fn spinning_bones(index: u16) -> &'static [(&'static str, f32)] {
    match index {
        CIRCULAR_SAW => &[("Blades", 1.0)],
        MINIGUN => &[("Barrels", 1.0), ("BarrelsSmall", 3.0)],
        BEAM_GUN => &[("Barrels", 1.0)],
        _ => &[],
    }
}

/// A view model as it is posed this frame: what the muzzle's effects read of it.
pub(crate) struct Posed<'a> {
    /// The weapon.
    pub(crate) model: &'a WeaponViewModel,
    /// The player's walk bob and damping.
    pub(crate) view: PlayerView,
}

impl ViewModelSlots for Posed<'_> {
    fn shot_stretch(&self) -> f32 {
        self.model.motion.stretch
    }

    fn shots(&self) -> &WeaponShots {
        &self.model.shots
    }

    fn slot_matrix(&self, slot: &ShotSlot, time: f32) -> Option<Mat4> {
        let upload = self.model;
        let weapon = upload.placement(&self.view);
        let offset = Mat4::from_rotation_translation(slot.child.rotation, slot.child.translation);
        let skeleton = &upload.skinned.skeleton;
        let names = (0..skeleton.bones().len()).map(|i| skeleton.bone_name(i).unwrap_or_default());
        let bone = match slot.child.parent_among(names) {
            SlotParent::Bone(bone) => bone,
            // The slot is the model's own ([`crate::muzzle`]).
            SlotParent::Origin => return Some(weapon * offset),
            SlotParent::Missing => return None,
        };
        let palette = upload.palette(time);
        attachment_transform(weapon, &palette, bone, offset)
    }
}

impl Posed<'_> {
    /// Where a projectile of this weapon leaves from: its `Barrel01` slot, from the eye in the view's own axes
    /// (T09-192). The model is drawn squeezed to look as with its own field of view in the pass's; the squeeze is
    /// undone here, since the shot is in the world and not in the pass. `None` for a model with no such slot.
    pub(crate) fn barrel_offset(&self, time: f32) -> Option<Vec3> {
        let slot = self.model.shots.barrel.as_ref()?;
        let at = self.slot_matrix(slot, time)?.transform_point3(Vec3::ZERO);
        let squeeze = self.model.squeeze;
        let offset = Vec3::new(at.x / squeeze, at.y / squeeze, at.z);
        offset.is_finite().then_some(offset)
    }
}

impl WeaponViewModel {
    /// What a shot shows at the muzzle.
    #[cfg(test)]
    pub(crate) fn shots(&self) -> &WeaponShots {
        &self.shots
    }

    /// Where the model is drawn in the viewmodel pass's camera space.
    fn placement(&self, view: &PlayerView) -> Mat4 {
        let offset = view.weapon_offset(self.view.bobbing_mul) + self.displacement;
        Mat4::from_scale(Vec3::new(self.squeeze, self.squeeze, 1.0))
            * self.view.transform(offset, self.two, self.left)
    }

    /// Whether `two` weapons are held, and the field of view the pass is drawn with when it is not this
    /// weapon's own (call every frame before posing).
    pub(crate) fn set_hands(&mut self, two: bool, pass_fov: Option<f32>) {
        self.two = two;
        let own = self.view.fov(two);
        self.squeeze = pass_fov.map_or(1.0, |pass| (pass * 0.5).tan() / (own * 0.5).tan());
    }

    /// This weapon's field of view as it is held.
    pub(crate) fn fov(&self) -> f32 {
        self.view.fov(self.two)
    }

    /// The parent-relative pose at `time`, without the turning parts' turn.
    fn local_pose(&self, time: f32) -> Vec<BoneTransform> {
        let model = &self.skinned;
        self.motion.pose(
            &model.skeleton,
            &model.animations,
            model.default_player(),
            time,
        )
    }

    /// The bone palette at `time`, the turning parts where they have got to.
    fn palette(&self, time: f32) -> Vec<Mat4> {
        let skeleton = &self.skinned.skeleton;
        let mut local = self.local_pose(time);
        for &(bone, factor) in &self.spin.bones {
            if let Some(part) = local.get_mut(bone) {
                part.rotation *= Quat::from_rotation_z(self.spin.angle * factor);
            }
        }
        if let Some(ampules) = &self.ampules {
            ampules.pose(skeleton, &self.skinned.animations, &mut local);
        }
        skeleton.model_transforms(&local).unwrap_or_default()
    }

    /// Which of the model's slots are seen at `time` (T09-890): the clip that plays, and the idle clip once a clip played
    /// once is over, show and hide them.
    fn seen_slots(&self, time: f32) -> Vec<bool> {
        self.slots.seen(&self.motion.played(
            &self.skinned.animations,
            self.skinned.default_player(),
            time,
        ))
    }

    /// The model plays `motion` from `time` on.
    fn play(&mut self, motion: Motion, time: f32) {
        let seen = self.seen_slots(time);
        self.slots.begin(seen);
        self.motion = motion;
    }

    /// The bone palette at `time`, for the pose scan (T09-881): every bone's matrix in the model's space.
    #[cfg(test)]
    pub(crate) fn drawn_palette(&self, time: f32) -> Vec<Mat4> {
        self.palette(time)
    }

    /// The names of the bones, in the order of [`Self::drawn_palette`].
    #[cfg(test)]
    pub(crate) fn drawn_bones(&self) -> Vec<String> {
        let skeleton = &self.skinned.skeleton;
        (0..skeleton.bones().len())
            .map(|i| skeleton.bone_name(i).unwrap_or("?").to_string())
            .collect()
    }

    /// The rounds left for the held weapon at `time` (call every frame after
    /// [`WeaponViewModel::set_state`]).
    pub(crate) fn set_rounds(&mut self, rounds: u32, time: f32) {
        let rest = matches!(
            self.state,
            Some(WeaponState::Idle | WeaponState::Boring | WeaponState::CantFire)
        );
        if let Some(ampules) = &mut self.ampules {
            ampules.update(rounds, rest, time);
        }
    }

    /// The animation whose name starts with `prefix`.
    fn animation(&self, prefix: &str) -> Option<u32> {
        let found = self.skinned.animations.iter().position(|a| {
            a.name
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        })?;
        u32::try_from(found).ok()
    }

    /// The held weapon's machine is in `state`, its spinning part at `spin` of full speed (call every frame
    /// before posing).
    pub(crate) fn set_state(&mut self, state: WeaponState, spin: f32, time: f32) {
        self.spin.turn(spin, time);
        if self.state == Some(state) {
            return;
        }
        let before = self.state.replace(state);
        match (&mut self.ampules, state) {
            (Some(ampules), WeaponState::BringingUp) => ampules.bring_up(time),
            (Some(ampules), WeaponState::PuttingDown) => ampules.put_down(time),
            _ => {}
        }
        let once = state_clip(state).and_then(|name| self.animation(name));
        if let Some(animation) = once {
            // A weapon that comes up starts at once.
            let from = (state != WeaponState::BringingUp).then(|| (self.local_pose(time), time));
            // The charging clip lasts the charge (`DoCharging`, T09-819); only the grenade launcher's model has one.
            let stretch = match self.skinned.animations.get(animation as usize) {
                Some(clip) if state == WeaponState::Charging => {
                    fire_stretch(clip.duration, self.view.charge.charging_time)
                }
                _ => 1.0,
            };
            let motion = Motion {
                stretch,
                backwards: state == WeaponState::PuttingDown,
                from,
                ..Motion::new(AnimationPlayer::once(animation, time))
            };
            self.play(motion, time);
        } else if self.motion.backwards
            || (before == Some(WeaponState::Boring) && state != WeaponState::Idle)
        {
            // The trigger ends the bored clip at once.
            self.play(Motion::new(self.skinned.default_player()), time);
        }
    }

    /// Where the held weapon is in its charge (`ss2_game::weapon_switch::PlayerWeapons::charge_clock`).
    pub(crate) fn set_charge(&mut self, clock: Option<ChargeClock>) {
        self.displacement = self.view.charge.displacement(clock);
    }

    /// A shot just fired (T09-036, `ss2_game::weapon_state::WeaponEvent::Fired`): start this
    /// weapon's own "Fire" animation playing once from `time`, if it has one.
    ///
    /// `recoil` is the shot's recoil duration (`ss2_game::weapon_state::recoil_duration`): the clip is played
    /// stretched to last that long (T09-480, `DoRecoil`).
    pub(crate) fn note_fired(&mut self, time: f32, recoil: f32) {
        if let Some(ampules) = &mut self.ampules {
            ampules.fired();
        }
        let mut clip = self.fire;
        if let Some(second) = self.fire_second {
            // The zap gun's pick is random in the original; a hash of the shot count stands in for it.
            self.shot_count = self.shot_count.wrapping_add(1);
            if self.shot_count.wrapping_mul(0x9E37_79B1) >> 31 == 1 {
                clip = Some(second);
            }
        }
        if let Some(animation) = clip {
            let length = self
                .skinned
                .animations
                .get(animation as usize)
                .map_or(0.0, |a| a.duration);
            let motion = Motion {
                stretch: fire_stretch(length, recoil),
                ..Motion::new(AnimationPlayer::once(animation, time))
            };
            self.play(motion, time);
        }
    }
}

/// The clip a weapon plays once as its machine enters `state`, by the start of its name.
fn state_clip(state: WeaponState) -> Option<&'static str> {
    match state {
        WeaponState::BringingUp | WeaponState::PuttingDown => Some("Activate"),
        WeaponState::Boring => Some("Boring"),
        WeaponState::Reload => Some("Reload"),
        WeaponState::Charging => Some("Wait"),
        _ => None,
    }
}

/// How many times as long as its own length a fire clip of `length` seconds plays for a shot whose recoil lasts
/// `recoil` seconds (`CBaseWeaponEntity::DoRecoil` scales the clip to the recoil, T09-480). Its own length (1) when
/// either is not a usable duration; the recoil is the clip's length already for a weapon whose minimum recoil is 0
/// (`ss2_game::weapon_state::recoil_duration`).
pub(crate) fn fire_stretch(length: f32, recoil: f32) -> f32 {
    if length.is_finite() && recoil.is_finite() && length > 0.0 && recoil > 0.0 {
        recoil / length
    } else {
        1.0
    }
}

/// Load weapon `index`'s view-model from `vfs` and upload it to `renderer`. `None` (with a logged reason) when
/// the weapon has no files, unreadable view numbers, or no animated build to draw — the frame simply shows no
/// weapon rather than failing.
pub(crate) fn load_weapon_viewmodel(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    index: u16,
) -> Option<WeaponViewModel> {
    load_held(renderer, vfs, index).map(|weapon| weapon.hand(false))
}

/// [`load_weapon_viewmodel`] for the left hand: mirrored, with that hand's muzzle effects.
pub(crate) fn load_left_viewmodel(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    index: u16,
) -> Option<WeaponViewModel> {
    load_held(renderer, vfs, index).map(|weapon| weapon.hand(true))
}

/// A weapon's view model for either hand: the meshes and textures are the same, only what a shot shows is not
/// (T03-109: a pair was read and uploaded twice).
struct HeldWeapon {
    right: WeaponViewModel,
    left_shots: WeaponShots,
}

impl HeldWeapon {
    fn hand(&self, left: bool) -> WeaponViewModel {
        let mut model = self.right.clone();
        if left {
            model.shots = self.left_shots.clone();
            model.left = true;
        }
        model
    }
}

/// The view models read and uploaded so far (T03-047): taking one into a hand copies it instead of reading its files
/// again, which held a frame for tens of milliseconds. Its handles are those of one upload of the level: a new one
/// needs a new cache.
#[derive(Default)]
pub(crate) struct ViewModelCache {
    /// By weapon; `None` for one that cannot be drawn.
    models: BTreeMap<u16, Option<HeldWeapon>>,
}

impl ViewModelCache {
    /// Weapon `index`'s view model for one hand, read the first time.
    pub(crate) fn get(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        index: u16,
        left: bool,
    ) -> Option<WeaponViewModel> {
        self.models
            .entry(index)
            .or_insert_with(|| load_held(renderer, vfs, index))
            .as_ref()
            .map(|weapon| weapon.hand(left))
    }

    /// Whether weapon `index` has been read, be it that it cannot be drawn.
    pub(crate) fn knows(&self, index: u16) -> bool {
        self.models.contains_key(&index)
    }

    /// Whether that view model has been read and can be drawn.
    #[cfg(test)]
    pub(crate) fn holds(&self, index: u16) -> bool {
        self.models.get(&index).is_some_and(Option::is_some)
    }
}

/// What the files say of a weapon as it is held: all of [`load_weapon_viewmodel`] that needs no renderer, for a thread
/// to read ([`crate::load_ahead`]).
pub(crate) struct WeaponFiles {
    model_path: String,
    view: WeaponView,
    built: StandaloneModel,
    /// What a shot shows with the weapon in the right hand, and in the left.
    shots: [WeaponShots; 2],
    /// The pictures of that ([`WeaponShots::named_pictures`]).
    pictures: Vec<(String, TextureData)>,
    /// What each clip shows and hides in the model's slots (T09-890).
    slot_changes: Vec<Vec<crate::weapon_slots::Change>>,
}

impl WeaponFiles {
    /// Every picture [`load_held`] sends to the graphics card.
    pub(crate) fn textures(&self) -> impl Iterator<Item = &TextureData> {
        let effects = self.pictures.iter().map(|(_, picture)| picture);
        self.built.textures.iter().chain(effects)
    }
}

/// The name [`WeaponFiles`] are set aside under by a plan, with the weapon's number.
pub(crate) const WEAPON_FILES: &str = "weapon files";

/// The clip a shot plays: the model's first animation called "Fire...".
fn fire_clip(skinned: &SkinnedModelData) -> Option<u32> {
    let mut names = skinned.animations.iter().map(|a| &a.name);
    let first = names.position(|n| n.to_ascii_lowercase().starts_with("fire"));
    first.map(|i| i as u32)
}

/// Read the files of weapon `index`; `None` (with a logged reason) when it has none that can be drawn.
pub(crate) fn read_weapon_files(vfs: &dyn Vfs, index: u16) -> Option<WeaponFiles> {
    let (model_path, view) = match read_weapon_view(vfs, index) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(weapon = index, error = %e, "view-model weapon's placement not read");
            return None;
        }
    };
    let path = match VfsPath::new(&model_path) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(weapon = index, model = %model_path, error = %e, "bad model path");
            return None;
        }
    };
    let built = match crate::load_ahead::standalone(vfs, &path) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(weapon = index, model = %model_path, error = %e, "model not loaded");
            return None;
        }
    };
    for line in &built.skipped {
        tracing::debug!(weapon = index, "skipped: {line}");
    }
    let fire = built.skinned.as_ref().and_then(|skinned| {
        let clip = fire_clip(skinned)?;
        Some(skinned.animations.get(clip as usize)?.name.clone())
    });
    let shots = [false, true].map(|left| {
        let mut shots = fire
            .as_ref()
            .map(|clip| crate::muzzle::weapon_shots(vfs, &model_path, clip, left))
            .transpose()
            .unwrap_or_else(|e| {
                tracing::warn!(weapon = index, error = %e, "muzzle effects not read");
                None
            })
            .unwrap_or_default();
        if index == BEAM_GUN {
            // T09-156: the beam's own model, drawn while the beam is on.
            shots.beam = beam_model(vfs).map(std::sync::Arc::new);
        }
        for what in &shots.missing {
            tracing::warn!(weapon = index, what, "muzzle effect not found");
        }
        shots
    });
    let named = shots.iter().flat_map(WeaponShots::named_pictures);
    let named: BTreeSet<String> = named.collect();
    let pictures = named.into_iter().filter_map(|path| {
        // One that cannot be read is left to the shot that shows it, which says so.
        let data = crate::particles_view::read_texture(vfs, &path).ok()?;
        Some((path, data))
    });
    let pictures = pictures.collect();
    let slot_changes = built
        .skinned
        .as_ref()
        .map(|skinned| crate::weapon_slots::clip_changes(vfs, &model_path, skinned))
        .transpose()
        .unwrap_or_else(|e| {
            tracing::warn!(weapon = index, error = %e, "what the clips show and hide not read");
            None
        })
        .unwrap_or_default();
    Some(WeaponFiles {
        model_path,
        view,
        built,
        shots,
        pictures,
        slot_changes,
    })
}

/// Load weapon `index`'s view-model from `vfs`, or take what a plan read of it, and upload it to `renderer`. `None` (with
/// a logged reason) when the weapon has no files, unreadable view numbers, or no animated build to draw — the frame
/// simply shows no weapon rather than failing.
fn load_held(renderer: &mut Renderer, vfs: &dyn Vfs, index: u16) -> Option<HeldWeapon> {
    let files = crate::load_ahead::memo(WEAPON_FILES, &index.to_string(), || {
        read_weapon_files(vfs, index)
    });
    let WeaponFiles {
        model_path,
        view,
        built,
        shots: [mut shots, mut left_shots],
        pictures,
        slot_changes,
    } = files?;
    let Some(skinned) = built.skinned else {
        tracing::warn!(
            weapon = index,
            model = %model_path,
            "the model has no animated build, so no idle pose (not drawn)"
        );
        return None;
    };
    let white = TextureData::solid([255; 4]);
    let mut textures = Vec::with_capacity(built.textures.len());
    for t in &built.textures {
        let handle = if renderer.supports(t.format) {
            renderer.create_texture(t).ok()
        } else {
            None
        };
        let handle = match handle {
            Some(h) => h,
            None => match renderer.create_texture(&white) {
                Ok(h) => h,
                Err(e) => {
                    tracing::warn!(weapon = index, error = %e, "texture not uploaded");
                    return None;
                }
            },
        };
        textures.push(handle);
    }
    let mut meshes = Vec::with_capacity(skinned.parts.len());
    for part in &skinned.parts {
        match create_skinned_part_mesh(renderer, part) {
            Ok(h) => meshes.push(h),
            Err(e) => {
                tracing::warn!(weapon = index, error = %e, "mesh not uploaded");
                return None;
            }
        }
    }
    let mut draws = model_draws(&skinned, (&meshes, &[]), &built.materials, &textures);
    for draw in &mut draws {
        // The view model is drawn without it.
        draw.refraction = None;
    }
    let slots = match Slots::upload(
        renderer,
        &skinned,
        slot_changes,
        &built.materials,
        &textures,
    ) {
        Ok(slots) => slots,
        Err(e) => {
            tracing::warn!(weapon = index, error = %e, "what sits in its slots not uploaded");
            Slots::default()
        }
    };
    let player = skinned.default_player();
    let fire = fire_clip(&skinned);
    // The zap gun alone picks between two clips (`GetRecoilAnim`).
    let fire_second = if index == ZAP_GUN {
        skinned
            .animations
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case("Fire02"))
            .map(|i| i as u32)
    } else {
        None
    };
    let names: Vec<&str> = (0..skinned.skeleton.bones().len())
        .map(|i| skinned.skeleton.bone_name(i).unwrap_or_default())
        .collect();
    let spin = Spin {
        bones: spinning_bones(index)
            .iter()
            .filter_map(|&(name, factor)| {
                let bone = names.iter().position(|n| n.eq_ignore_ascii_case(name))?;
                Some((bone, factor))
            })
            .collect(),
        speed: view.spin_speed_deg.to_radians(),
        ..Spin::default()
    };
    let mut on_gpu: BTreeMap<String, Option<TextureHandle>> = BTreeMap::new();
    // Drawn as particles, whose pictures the texture detail leaves whole (T04-193).
    for (path, data) in pictures {
        if let Ok(texture) = renderer.create_texture_whole(&data) {
            on_gpu.insert(path, Some(texture));
        }
    }
    on_gpu.extend(shots.beam_pictures(renderer));
    shots.pictures = std::sync::Arc::new(on_gpu);
    left_shots.pictures = std::sync::Arc::clone(&shots.pictures);
    let right = WeaponViewModel {
        ampules: crate::ampules::Ampules::of(&skinned.animations),
        slots,
        state: None,
        spin,
        shots,
        skinned,
        draws,
        view,
        motion: Motion::new(player),
        fire,
        fire_second,
        shot_count: 0,
        displacement: Vec3::ZERO,
        left: false,
        two: false,
        squeeze: 1.0,
    };
    Some(HeldWeapon { right, left_shots })
}

/// `upload`'s draws at `time` seconds, posed with its idle animation player (or, for a shot's own
/// `time` window, the "Fire" animation [`WeaponViewModel::note_fired`] last started — [`pose`]
/// itself decides whether that one-shot animation has finished and falls back to the idle pose,
/// a plain function of `time`, so nothing needs to actively switch it back), placed at the static
/// placement plus `view`'s walk-bob/damping offset (T09-008:
/// [`ss2_game::player_view::PlayerView::weapon_offset`], scaled by this weapon's own
/// `bwrp_fBobbingMul`), and its [`ViewModel`] numbers, for [`Renderer::set_viewmodel`].
pub(crate) fn pose(upload: &WeaponViewModel, time: f32, view: &PlayerView) -> ViewModel {
    let palette: Arc<[Mat4]> = upload.palette(time).into();
    let transform = upload.placement(view);
    let slots = upload
        .slots
        .draws(&upload.seen_slots(time), transform, &palette);
    let draws = upload
        .draws
        .iter()
        .map(|draw| SkinnedDraw {
            transform,
            palette: Arc::clone(&palette),
            ..draw.clone()
        })
        .chain(slots)
        .collect();
    ViewModel {
        draws,
        fov_x_at_4_3: upload.fov(),
        near: upload.view.near,
    }
}

/// Both hands' weapons as one view model, drawn with the right one's field of view; `None` with neither.
pub(crate) fn pose_hands(
    right: Option<&WeaponViewModel>,
    left: Option<&WeaponViewModel>,
    time: f32,
    view: &PlayerView,
) -> Option<ViewModel> {
    let mut out = right.map(|r| pose(r, time, view));
    if let Some(left) = left {
        let posed = pose(left, time, view);
        match &mut out {
            Some(out) => out.draws.extend(posed.draws),
            None => out = Some(posed),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T09-922: at full speed the barrels have another angle in every frame, also after an hour in the level: they stood still from the
    /// eighteenth minute on.
    #[test]
    fn a_spinning_weapon_still_spins_after_an_hour() {
        for minutes in [1.0, 10.0, 20.0, 120.0, 240.0] {
            let mut spin = Spin {
                bones: vec![(0, 1.0)],
                speed: 1.0,
                ..Spin::default()
            };
            let mut angles = std::collections::BTreeSet::new();
            for frame in 0..60 {
                spin.turn(1.0, minutes * 60.0 + frame as f32 / 60.0);
                angles.insert(spin.angle.to_bits());
                assert!((0.0..=std::f32::consts::TAU).contains(&spin.angle));
            }
            let seen = angles.len();
            assert!(
                seen >= 30,
                "{seen} angles in a second after {minutes} minutes"
            );
        }
    }

    use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};
    use ss2_vfs::MemoryVfs;

    /// T09-480: the zap gun's tap (clip 0.495 s, recoil 0.25 s) plays twice as fast; the auto shotgun's clip
    /// (0.833 s in 1.0 s) plays slower; a clip with no usable length or recoil keeps its own.
    /// T09-188: a shot starts at once, the idle clip comes in over 0.2 s after it, and so does a put-down.
    #[test]
    fn the_idle_clip_comes_in_over_a_fifth_of_a_second_after_a_shot() {
        use ss2_render_api::skinning::SkeletonBone;
        use ss2_world::scene::{AnimKey, BoneTrack};
        let skeleton = SkeletonData::new(vec![SkeletonBone {
            id: 0,
            inverse_bind: Mat4::IDENTITY,
            parent: None,
            rest: BoneTransform::IDENTITY,
        }])
        .unwrap();
        let clip = |name: &str, keys: &[(f32, f32)]| SkeletalAnimation {
            name: name.into(),
            duration: 1.0,
            tracks: vec![BoneTrack {
                bone: 0,
                translations: keys
                    .iter()
                    .map(|&(time, x)| AnimKey {
                        time,
                        value: [x, 0.0, 0.0],
                    })
                    .collect(),
                rotations: Vec::new(),
            }],
        };
        let clips = [
            clip("Idle", &[(0.0, 0.0)]),
            clip("Fire", &[(0.0, 2.0), (1.0, 4.0)]),
        ];
        let idle = AnimationPlayer::looping(0, 0.0);
        let x = |m: &Motion, time: f32| m.pose(&skeleton, &clips, idle, time)[0].translation.x;
        // Stretched to half a second, from 10 s on.
        let shot = Motion {
            stretch: 0.5,
            ..Motion::new(AnimationPlayer::once(1, 10.0))
        };
        assert_eq!(x(&shot, 10.0), 2.0, "at once");
        assert!((x(&shot, 10.25) - 3.0).abs() < 1e-4);
        assert!((x(&shot, 10.6) - 2.0).abs() < 1e-3, "half way to idle");
        assert_eq!(x(&shot, 10.75), 0.0);
        // Put down from the idle pose: backwards, from the clip's end.
        let down = Motion {
            backwards: true,
            from: Some((skeleton.rest_pose(), 10.0)),
            ..Motion::new(AnimationPlayer::once(1, 10.0))
        };
        assert_eq!(x(&down, 10.0), 0.0);
        assert!((x(&down, 10.1) - 1.9).abs() < 1e-3);
        assert!((x(&down, 10.5) - 3.0).abs() < 1e-3);
    }

    /// T09-890: what the clips show and hide goes by the clip's own time, a shot's clip being stretched to its recoil;
    /// once it is over the idle clip has its turn, and a clip played backwards has none.
    #[test]
    fn the_slots_follow_the_clip_that_plays_at_its_own_speed() {
        let clip = |name: &str, duration: f32| SkeletalAnimation {
            name: name.into(),
            duration,
            tracks: Vec::new(),
        };
        let clips = [clip("Idle", 2.0), clip("Fire", 0.5)];
        let idle = AnimationPlayer::looping(0, 0.0);
        let shot = Motion {
            stretch: 2.0,
            ..Motion::new(AnimationPlayer::once(1, 10.0))
        };
        assert_eq!(shot.played(&clips, idle, 10.5), [(1, 0.25, 0.5)]);
        let over = shot.played(&clips, idle, 11.25);
        assert_eq!(over, [(1, f32::INFINITY, 0.5), (0, 0.25, 2.0)]);
        assert_eq!(
            Motion::new(idle).played(&clips, idle, 3.0),
            [(0, 3.0, 2.0)],
            "the idle clip goes round"
        );
        let down = Motion {
            backwards: true,
            ..Motion::new(AnimationPlayer::once(1, 10.0))
        };
        assert_eq!(down.played(&clips, idle, 10.2), []);
    }

    /// T09-890: a model in a slot is drawn with the weapon, on its bone, while the slot is seen (no game files; needs a
    /// graphics adapter).
    #[test]
    fn what_sits_in_a_slot_is_drawn_with_the_weapon() {
        let _gpu = crate::test_frames::gpu_guard();
        let mut renderer = match Renderer::new_offscreen((64, 64)) {
            Ok(r) => r,
            Err(ss2_render::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let materials = [ss2_render_api::scene_data::MaterialData::FALLBACK];
        let mut skinned = ss2_world::scene::test_skinned_bar_with_attachment();
        let mut drawn = |skinned: &SkinnedModelData| {
            let mesh = create_skinned_part_mesh(&mut renderer, &skinned.parts[0]).unwrap();
            let slots = Slots::upload(&mut renderer, skinned, Vec::new(), &materials, &[]).unwrap();
            let model = WeaponViewModel {
                draws: model_draws(skinned, (&[mesh], &[]), &materials, &[]),
                view: WeaponView {
                    position: Vec3::new(0.3, -0.2, -0.5),
                    heading_pitch_deg: (0.0, 0.0),
                    fov_x_at_4_3: 1.0,
                    double_position: Vec3::ZERO,
                    double_heading_pitch_deg: (0.0, 0.0),
                    double_fov_x_at_4_3: 1.0,
                    bobbing_mul: 1.0,
                    near: 0.1,
                    spin_speed_deg: 0.0,
                    charge: ChargeNumbers::default(),
                },
                motion: Motion::new(AnimationPlayer::once(0, 0.0)),
                fire: None,
                fire_second: None,
                shot_count: 0,
                shots: WeaponShots::default(),
                displacement: Vec3::ZERO,
                state: None,
                spin: Spin::default(),
                ampules: None,
                slots,
                skinned: skinned.clone(),
                left: false,
                two: false,
                squeeze: 1.0,
            };
            // The bar is bent by a quarter turn, so the slot over its tip lies beside it.
            pose(&model, 1.0, &PlayerView::new()).draws
        };
        let draws = drawn(&skinned);
        assert_eq!(draws.len(), 2, "the bar and the cube in its slot");
        let at = draws[1].transform.transform_point3(Vec3::ZERO);
        let tip = Vec3::new(0.3, -0.2, -0.5) + Vec3::new(-0.5, 1.0, 0.0);
        assert!(at.abs_diff_eq(tip, 1e-4), "{at}");
        skinned.attachments[0].hidden = true;
        assert_eq!(drawn(&skinned).len(), 1, "a hidden slot is not drawn");
    }

    #[test]
    fn a_charging_weapon_plays_its_wait_clip() {
        assert_eq!(state_clip(WeaponState::Charging), Some("Wait"));
        assert_eq!(state_clip(WeaponState::Idle), None);
    }

    #[test]
    fn a_fire_clip_is_stretched_to_the_recoil() {
        assert!((fire_stretch(0.495, 0.25) - 0.505).abs() < 0.001);
        assert!((fire_stretch(0.833, 1.0) - 1.2).abs() < 0.001);
        assert_eq!(fire_stretch(0.5, 0.5), 1.0);
        for (length, recoil) in [
            (0.0, 0.5),
            (0.5, 0.0),
            (f32::NAN, 0.5),
            (0.5, f32::INFINITY),
        ] {
            assert_eq!(fire_stretch(length, recoil), 1.0, "{length} {recoil}");
        }
    }

    #[test]
    fn the_left_hand_s_weapon_is_the_right_one_s_picture_mirrored() {
        let view = WeaponView {
            position: Vec3::new(0.3, -0.2, -0.5),
            heading_pitch_deg: (10.0, 5.0),
            fov_x_at_4_3: 1.0,
            double_position: Vec3::new(0.4, -0.2, -0.5),
            double_heading_pitch_deg: (10.0, 5.0),
            double_fov_x_at_4_3: 1.0,
            bobbing_mul: 1.0,
            near: 0.1,
            spin_speed_deg: 0.0,
            charge: ChargeNumbers::default(),
        };
        let point = Vec3::new(0.1, 0.2, -0.3);
        let right = view
            .transform(Vec3::ZERO, true, false)
            .transform_point3(point);
        let left = view
            .transform(Vec3::ZERO, true, true)
            .transform_point3(point);
        assert!(left.abs_diff_eq(Vec3::new(-right.x, right.y, right.z), 1.0e-6));
        // Both bob the same way.
        let bob = Vec3::new(0.01, 0.0, 0.0);
        let moved = |left: bool| {
            let at = |offset| view.transform(offset, true, left).transform_point3(point);
            at(bob).x - at(Vec3::ZERO).x
        };
        assert!(moved(true) * moved(false) > 0.0);
    }

    #[test]
    fn weapon_paths_name_the_ep_files_and_leave_out_indices_without_one() {
        let (params, rendering) = weapon_paths(12).unwrap();
        // `VfsPath` is normalized to lower case (`docs/re/...`; `ss2_vfs::VfsPath` module docs).
        assert_eq!(
            params.as_str(),
            "content/serioussam2/databases/entityparams/coltweapon.ep"
        );
        assert_eq!(
            rendering.as_str(),
            "content/serioussam2/databases/entityparams/coltweaponrendering.ep"
        );
        assert!(weapon_paths(14).is_none(), "combo weapons: no files");
        assert!(weapon_paths(17).is_none());
    }

    /// A minimal weapon params file: `SBaseWeaponParams`-shaped (model at position 0, by the class's real member
    /// order) and a minimal rendering file (`SBaseWeaponRenderingParams`-shaped, position, angle, FOV, bobbing
    /// multiplier, double-weapon triple, front clip distance).
    fn weapon_ep_files(model_path: &str) -> (Vec<u8>, Vec<u8>) {
        let params = {
            let mut b = MetaBuilder::new();
            let model = b.file_ref(model_path, 0x4_0000);
            b.external_type(100, "CModelConfiguration");
            b.type_block(TypeBlock::primitive(0, "SLONG", 4, 4));
            b.type_block(TypeBlock::pointer(1, "CModelConfiguration*", 100));
            b.type_block(TypeBlock::short(2, "CDynamicContainer<CResource>", 0, 8, 3));
            b.type_block(TypeBlock::class(3, "CResource", 4, 5, None, &[("1", 0)]));
            b.type_block(TypeBlock::class(
                4,
                "CResourceFile",
                3,
                5,
                None,
                &[("rf_crsShared", 2)],
            ));
            b.type_block(TypeBlock::class(5, "CEntityParams", 1, 5, None, &[]));
            b.type_block(TypeBlock::class(
                6,
                "SBaseWeaponParams",
                1,
                5,
                Some(5),
                &[("bwp_pmcModel", 1)],
            ));
            b.external_object(5, model, 1, 100);
            b.object(0, 4, ObjectBytes::new().dynamic_container(&[1]).finish());
            b.object(1, 6, ObjectBytes::new().object_ref(Some(5)).finish());
            b.build().unwrap()
        };
        let rendering = {
            let mut b = MetaBuilder::new();
            b.type_block(TypeBlock::primitive(0, "FLOAT", 4, 4));
            b.type_block(TypeBlock::class(
                1,
                "Vector3f",
                1,
                5,
                None,
                &[(".1", 0), (".2", 0), (".3", 0)],
            ));
            b.type_block(TypeBlock::short(2, "CDynamicContainer<CResource>", 0, 8, 3));
            b.type_block(TypeBlock::class(3, "CResource", 4, 5, None, &[]));
            b.type_block(TypeBlock::class(
                4,
                "CResourceFile",
                3,
                5,
                None,
                &[("rf_crsShared", 2)],
            ));
            b.type_block(TypeBlock::class(5, "CEntityParams", 1, 5, None, &[]));
            b.type_block(TypeBlock::class(
                6,
                "SBaseWeaponRenderingParams",
                1,
                5,
                Some(5),
                &[
                    (".1", 1),
                    (".2", 1),
                    (".3", 0),
                    (".5", 0),
                    ("bwrp_vPositionDoubleWeapon", 1),
                    ("bwrp_vAngleDoubleWeapon", 1),
                    ("bwrp_fFOVDoubleWeapon", 0),
                    (".4", 0),
                ],
            ));
            b.object(0, 4, ObjectBytes::new().dynamic_container(&[1]).finish());
            let position = ObjectBytes::new().f32(0.2).f32(-0.3).f32(-0.5).finish();
            let angle = ObjectBytes::new().f32(6.0).f32(-4.0).f32(0.0).finish();
            let double_pos = ObjectBytes::new().f32(0.0).f32(0.0).f32(0.0).finish();
            let double_angle = ObjectBytes::new().f32(0.0).f32(0.0).f32(0.0).finish();
            let mut members = ObjectBytes::new();
            members = members.raw(&position).raw(&angle).f32(0.8262).f32(1.0);
            members = members.raw(&double_pos).raw(&double_angle).f32(0.8262);
            members = members.f32(0.1);
            b.object(1, 6, members.finish());
            b.build().unwrap()
        };
        (params, rendering)
    }

    #[test]
    fn the_weapon_s_view_numbers_are_read_by_position_not_by_name() {
        let (params, rendering) =
            weapon_ep_files("Content/SeriousSam2/Models/Weapons/Colt/Colt.mdl");
        let vfs = MemoryVfs::from_files([
            (
                "content/serioussam2/databases/entityparams/coltweapon.ep",
                params.as_slice(),
            ),
            (
                "content/serioussam2/databases/entityparams/coltweaponrendering.ep",
                rendering.as_slice(),
            ),
        ])
        .unwrap();
        let (model, view) = read_weapon_view(&vfs, 12).unwrap();
        assert_eq!(model, "Content/SeriousSam2/Models/Weapons/Colt/Colt.mdl");
        assert!((view.position.x - 0.2).abs() < 1e-5);
        assert!((view.position.y - -0.3).abs() < 1e-5);
        assert!((view.position.z - -0.5).abs() < 1e-5);
        assert_eq!(view.heading_pitch_deg, (6.0, -4.0));
        assert!((view.fov_x_at_4_3 - 0.8262).abs() < 1e-5);
        assert!((view.bobbing_mul - 1.0).abs() < 1e-5);
        assert!((view.near - 0.1).abs() < 1e-5);
        // A weapon with no files at all does not read.
        assert!(read_weapon_view(&vfs, 14).is_err());
    }

    /// Data-gated: [`DEFAULT_WEAPON`]'s own `.mdl` (its first-person model, found through its `.ep` files)
    /// loads an animated build with an idle animation among its animations (not necessarily the one chosen as
    /// [`ss2_world::scene::SkinnedModelData::default_player`], but present, as every weapon's own build must
    /// have for a believable view-model). Skips without `SS2_DATA_DIR`.
    #[test]
    fn the_default_weapon_s_model_loads_with_an_idle_animation() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let (model_path, _view) = read_weapon_view(&vfs, DEFAULT_WEAPON).unwrap();
        let path = VfsPath::new(&model_path).unwrap();
        let built = load_standalone_model(&vfs, &path, &LoadOptions::default()).unwrap();
        let skinned = built
            .skinned
            .unwrap_or_else(|| panic!("{model_path}: no animated build ({:?})", built.skipped));
        assert!(
            skinned
                .animations
                .iter()
                .any(|a| a.name.to_ascii_lowercase().contains("idle")),
            "{model_path}: no idle animation among {:?}",
            skinned
                .animations
                .iter()
                .map(|a| &a.name)
                .collect::<Vec<_>>()
        );
    }

    /// Data-gated: loading and posing [`DEFAULT_WEAPON`]'s view-model the way [`crate::app`]'s `redraw` does
    /// every frame — [`load_weapon_viewmodel`] then [`pose`] — gives a non-empty, finite [`ViewModel`] that the
    /// renderer accepts (`Renderer::set_viewmodel`). Skips without `SS2_DATA_DIR` or a GPU adapter.
    #[test]
    fn the_app_builds_a_viewmodel_for_the_default_weapon() {
        let _gpu = crate::test_frames::gpu_guard();
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).unwrap();
        let mut renderer = match Renderer::new_offscreen((160, 90)) {
            Ok(r) => r,
            Err(ss2_render::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let upload = load_weapon_viewmodel(&mut renderer, &vfs, DEFAULT_WEAPON)
            .expect("the default weapon's view-model loads from the real install");
        let view = PlayerView::new();
        let vm = pose(&upload, 0.0, &view);
        assert!(!vm.draws.is_empty(), "at least one draw per model part");
        assert!(vm.fov_x_at_4_3.is_finite() && vm.fov_x_at_4_3 > 0.0);
        assert!(vm.near.is_finite() && vm.near > 0.0);
        renderer
            .set_viewmodel(Some(vm))
            .expect("the renderer accepts the posed view-model");
        // Posing again later (a later frame) still works and still draws something.
        let vm_later = pose(&upload, 1.5, &view);
        assert!(!vm_later.draws.is_empty());
    }

    /// The zap gun's own numbers (data-gated): a held charge draws the model back by up to 0.1 m,
    /// and nothing moves it outside a charge.
    #[test]
    fn the_retail_zap_gun_is_drawn_back_while_it_charges() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
        let (_, view) = read_weapon_view(&vfs, 1).expect("the zap gun's files");
        let charge = view.charge;
        assert_eq!(charge.offset, Vec2::splat(0.005));
        assert_eq!(charge.frequency, Vec2::new(5.0, 6.0));
        assert_eq!(
            (
                charge.offset_z,
                charge.offset_z_exponent,
                charge.charging_time
            ),
            (0.1, 3.0, 0.8)
        );
        let held = charge.displacement(Some(ChargeClock {
            since_start: 1.0,
            charging: true,
            recoil_duration: 0.25,
        }));
        assert!((held.z - 0.095).abs() < 1e-3, "{held}");
        assert_eq!(charge.displacement(None), Vec3::ZERO);
    }

    /// The weapons whose hand is a further mesh of their model (data-gated): all of it is built,
    /// on the weapon's skeleton, with nothing left out.
    #[test]
    fn the_retail_view_models_have_their_hands() {
        let dir = ss2_testkit::require_game_data!();
        let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
        // The weapon and the parts of its first mesh alone.
        for (index, first_mesh_parts) in [(1, 5), (4, 5), (9, 4), (11, 4), (12, 3)] {
            let (path, _) = read_weapon_view(&vfs, index).expect("the weapon's files");
            let path = VfsPath::new(&path).unwrap();
            let built = load_standalone_model(&vfs, &path, &LoadOptions::default()).unwrap();
            let parts = built.skinned.expect("animated").parts.len();
            println!("weapon {index}: {parts} parts, {:?}", built.skipped);
            assert!(parts > first_mesh_parts, "weapon {index}: {parts}");
        }
    }
}
