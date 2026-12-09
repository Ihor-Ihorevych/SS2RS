//! Sam's own body, drawn while the view is behind him (T09-222, `ss2_game::third_person`).
//!
//! A child of [`super`] so it can use its private model cache, draw builder and tool placement. The body's draws
//! are added (hidden) to the renderer's skinned pool whenever the puppets' part of it is rebuilt ([`PlayerBody::add`]);
//! every frame [`PlayerBody::update`] either places and poses them, by the clip
//! [`ss2_game::third_person::BodyAnimation`] chooses, or hides them. The weapons in his hands are the weapons'
//! character tools (`PlayerWeapon_Colt_R.ctl` and the like), drawn on the model's attachment slot or bone the tool
//! names, like a character's tools ([`PlayerBody::tool_batches`]).

use ss2_core::math::Quat;
use ss2_game::play::PlaySession;
use ss2_game::third_person::{self, BodyAnimation, PLAYER_MODEL, PLAYER_PARAMS};

use super::*;

/// Where a hidden draw sits: far below any level, outside every view.
fn hidden() -> Mat4 {
    Mat4::from_translation(Vec3::new(0.0, -100_000.0, 0.0))
}

/// Sam's draws and his animation.
#[derive(Default)]
pub(crate) struct PlayerBody {
    /// The first of his draws in the skinned pool and how many; `None` before [`Self::add`] or without a model.
    slot: Option<(usize, usize)>,
    shown: bool,
    animation: Option<BodyAnimation>,
    /// The animation was looked for (it is not looked for again when the model has none).
    looked: bool,
    /// The weapons the tools were read for (right hand, left hand), and the tools' `.ctl` paths.
    tools_for: Option<(Option<u16>, Option<u16>)>,
    tools: Vec<String>,
    /// Where he stands and his pose this frame, for his tools.
    transform: Mat4,
    palette: Vec<Mat4>,
    /// The animation clock at the last update.
    clock: Option<f64>,
}

impl PlayerBody {
    /// Add Sam's draws (hidden) to `draws`: call whenever the puppets' part of the skinned pool is rebuilt.
    pub(crate) fn add(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        cache: &mut PuppetModelCache,
        draws: &mut Vec<SkinnedDraw>,
    ) {
        self.shown = false;
        self.slot = None;
        if !cache.models.contains_key(PLAYER_MODEL) {
            let model = load_and_upload(renderer, vfs, PLAYER_MODEL);
            cache.models.insert(PLAYER_MODEL.to_string(), model);
        }
        let Some(Some(model)) = cache.models.get(PLAYER_MODEL) else {
            return;
        };
        let first = draws.len();
        let parts = push_draws(draws, model, hidden());
        self.slot = Some((first, parts));
    }

    /// Place and pose Sam for this frame, or hide him when the view is not behind him. `right` and `left` are the
    /// weapons in his hands; `time` is the animation clock.
    ///
    /// # Errors
    /// When the renderer refuses a matrix or a palette.
    pub(crate) fn update(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        cache: &mut PuppetModelCache,
        session: &PlaySession,
        (right, left): (Option<u16>, Option<u16>),
        time: f64,
    ) -> Result<(), String> {
        let dt = self.clock.map_or(0.0, |c| (time - c).max(0.0) as f32);
        self.clock = Some(time);
        let Some((first, parts)) = self.slot else {
            return Ok(());
        };
        if !session.renders_in_third_person() {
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
        if !self.looked {
            self.looked = true;
            self.animation = BodyAnimation::load(vfs, PLAYER_MODEL, PLAYER_PARAMS);
        }
        if self.tools_for != Some((right, left)) {
            self.tools_for = Some((right, left));
            self.tools.clear();
            if let Some(path) = right.and_then(|w| third_person::weapon_tools(vfs, w).0) {
                self.tools.push(path);
            }
            if let Some(path) = left.and_then(|w| third_person::weapon_tools(vfs, w).1) {
                self.tools.push(path);
            }
            cache.load_tools(renderer, vfs, &self.tools);
        }
        let Some(Some(model)) = cache.models.get(PLAYER_MODEL) else {
            return Ok(());
        };
        let held: Vec<String> = if session.hands_busy() {
            Vec::new()
        } else {
            self.tools
                .iter()
                .map(|t| third_person::tool_id(t))
                .collect()
        };
        let clip = self.animation.as_mut().and_then(|a| {
            a.update(&session.body_motion(held), dt);
            a.clip().map(|(name, at)| (name.to_string(), at))
        });
        let player = clip
            .as_ref()
            .and_then(|(name, at)| {
                let index = model
                    .skinned
                    .animations
                    .iter()
                    .position(|a| a.name.eq_ignore_ascii_case(name))?;
                Some((AnimationPlayer::once(index as u32, 0.0), *at))
            })
            .unwrap_or_else(|| (model.skinned.default_player(), time as f32));
        self.palette = model.skinned.palette_of(&player.0, player.1);
        let (feet, yaw) = session.body_placement();
        self.transform = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), feet);
        for i in 0..parts {
            renderer
                .set_skinned_transform(first + i, self.transform)
                .map_err(|e| e.to_string())?;
            renderer
                .set_bone_palette(first + i, &self.palette)
                .map_err(|e| e.to_string())?;
        }
        self.shown = true;
        Ok(())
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
        let Some(Some(model)) = cache.models.get(PLAYER_MODEL) else {
            return batches;
        };
        for path in &self.tools {
            let Some(Some(look)) = cache.tools.get(&path.to_ascii_lowercase()) else {
                continue;
            };
            let Some((bone, offset)) = tool_place(&model.skinned, look) else {
                continue;
            };
            let offset = offset * Mat4::from_scale(Vec3::splat(look.stretch)) * look.local;
            let Some(world) = attachment_transform(self.transform, &self.palette, bone, offset)
            else {
                continue;
            };
            for part in &look.parts {
                batches.push(WorldBatch {
                    mesh: part.mesh,
                    texture: part.texture,
                    tint: part.tint,
                    alpha_cutoff: part.alpha_cutoff,
                    instances: vec![world],
                    lightmap: None,
                    shade: part.shade.clone(),
                    passes: part.passes.clone(),
                });
            }
        }
        batches
    }
}

#[path = "puppet_player_ride.rs"]
mod ride;
