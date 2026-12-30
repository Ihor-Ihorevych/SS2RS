//! A living puppet that is knocked out (T09-066; the rules: `docs/re/puppet-legged-sequences.md` section 1).
//!
//! The way it was hit chooses the clip it falls with, as for the dead, and its body goes limp in it the
//! same way ([`super::corpse_fall`]). It lies for the time its file gives (or as long as the clip takes), then
//! stands up where the body lies: one that lies on its back with its feet ahead of it, one that lies on its face with
//! its head ahead, each with a clip of its own. A model without such a clip is not knocked out at all.
//!
//! **Stand-in:** the original blends the lying skeleton into the clip it gets up with, bone by bone, over a
//! second; here the pose is cross-faded as between any two clips, and the model turns upright meanwhile.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::query::SpatialQuery;
use ss2_sim::{EntityModel, SimpleWorld, Transform};

use super::corpse_fall::CorpseFall;
use super::{
    KNOCK_OUT_GET_UP_SECONDS, KnockOutState, PuppetRuntime, moving_selector, settle_in_place,
};
use crate::facing::{direction_of, heading_of};
use crate::ground::{Ground, GroundEnv};
use crate::model_clips::ModelClips;
use crate::moving_anim::{self, Selector, direction, pose};
use crate::puppet_anim::AnimIntent;

/// The clip it gets up with runs into the next one over this, seconds.
const GET_UP_TAIL: f32 = 0.2;
/// The event of its model's sound scheme that is heard as it falls.
const SOUND: &str = "KnockOut";
/// Below this share of its length along the floor a body lies neither way: it stands up as it faced.
const LIES: f32 = 0.2;

/// Every puppet's clips and lerp time, by its parameter file.
type Clips = BTreeMap<String, (Arc<ModelClips>, f32)>;

/// The body of a puppet that is knocked out.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct KnockedOut {
    clip: String,
    seconds: f32,
    /// How long it has been down.
    age: f32,
    /// When it gets up, seconds after it fell.
    until: f32,
    /// Its motion; `None` for one that stays where it was hit.
    fall: Option<CorpseFall>,
    /// Whether it has come to lie still.
    still: bool,
    /// How it gets up, once it does.
    rise: Option<Rise>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Rise {
    from: Mat4,
    to: Mat4,
    /// How far it is, seconds.
    age: f32,
}

impl KnockedOut {
    /// The clip it fell with and its length.
    pub(super) fn clip(&self) -> (String, f32) {
        (self.clip.clone(), self.seconds)
    }

    /// Seconds since it fell.
    pub(super) fn age(&self) -> f32 {
        self.age
    }

    /// The motion of the body it leaves when the hits on `p` kill it now.
    pub(super) fn killed(&self, p: &PuppetRuntime) -> Option<CorpseFall> {
        let mut fall = self.fall.clone()?;
        fall.push(p.death_motion.clone().take_burst(p.mass));
        Some(fall)
    }
}

impl PuppetRuntime {
    /// A melee kick of `impulse` on the body of the living puppet (T09-122;
    /// `OnAnimEventMeleeDamage`): impulse over mass is added to its speed, also when the damage
    /// that comes with it is refused. A walker is lifted off the floor by the upward part, and the
    /// body's motor brakes the rest. **Stand-ins:** a boss is not moved (as by every other push
    /// here), nor is a fixed mount.
    pub(super) fn kick_body(&mut self, impulse: Vec3) {
        if !self.alive || self.script.boss || self.fixed_mount || !impulse.is_finite() {
            return;
        }
        let mass = self
            .mass
            .unwrap_or(crate::solid_bodies::PLAYER_MASS)
            .max(1.0);
        if self.vigour.is_ball() {
            // A body of the physics itself: no burst of damage is needed to set it going.
            self.vigour.push(impulse, i32::MAX, mass);
            return;
        }
        let speed = impulse / mass;
        if let Some(fall) = self.ko_body.as_mut().and_then(|b| b.fall.as_mut()) {
            fall.push(speed);
            return;
        }
        self.death_motion.kick(speed);
        if speed.y > 0.0 && self.walks_on_ground() && !self.on_arc {
            self.ground.leap(self.position, speed.y);
        }
    }

    /// Its body, while it falls or lies knocked out and has not begun to get up.
    pub(super) fn lying(&self) -> Option<&KnockedOut> {
        self.ko_body.as_ref().filter(|b| b.rise.is_none())
    }

    /// Where its model's own origin is: where it stands, but for one that is knocked out.
    pub(crate) fn model_origin(&self) -> Vec3 {
        if self.ko_body.is_some() {
            self.model_transform.w_axis.truncate()
        } else {
            self.position
        }
    }

    /// T08-156, a co-op replica: whether it is down is what the host's word (its [`AnimIntent`]) says, never what a hit
    /// of this machine's own did: nothing here counts the time until it gets up.
    pub(super) fn knocked_down_as_told(&mut self) {
        self.ko = if self.anim == AnimIntent::KnockedOut {
            KnockOutState::Down {
                remaining: KNOCK_OUT_GET_UP_SECONDS,
            }
        } else {
            KnockOutState::None
        };
    }

    fn knocked_selector(&self, pose: i32, direction: i32) -> Selector {
        Selector {
            pose,
            ..moving_selector(self, direction, self.locomotion.class())
        }
    }

    /// Fall down: `false` when its model has no clip for it.
    fn fall_down(&mut self, clips: &ModelClips, sleep: f32) -> bool {
        let yaw = heading_of(super::puppet_forward(self));
        let way = moving_anim::fall_direction(self.death_push, yaw);
        let now = moving_selector(self, way, self.locomotion.class()).pose;
        let wanted = self.knocked_selector(now, way);
        let seed = self.entity.to_u64();
        let Some((clip, seconds)) =
            moving_anim::transition_clip(clips, &wanted, pose::KNOCKED_OUT, seed)
        else {
            return false;
        };
        let fall = CorpseFall::of(self);
        let _ = self.death_motion.take_burst(self.mass);
        self.death_motion.stop_shove();
        self.actions.say(crate::action_run::SoundRequest {
            entity: self.entity,
            position: self.position,
            scheme_id: SOUND.to_owned(),
            params_path: self.model_params().map(str::to_owned),
        });
        self.locomotion.play_once(clip.clone(), seconds);
        self.model_transform.w_axis = self.position.extend(1.0);
        self.ko_body = Some(KnockedOut {
            clip,
            seconds,
            age: 0.0,
            until: seconds.max(sleep),
            fall,
            still: false,
            rise: None,
        });
        true
    }
}

/// One tick of `puppet`'s knock-out: `true` while it is down or gets up (it neither thinks nor walks).
pub(super) fn lie<S: SpatialQuery>(
    model: &mut EntityModel<SimpleWorld>,
    puppet: &mut PuppetRuntime,
    clips: &Clips,
    env: &GroundEnv<'_, S>,
    dt: f32,
) -> bool {
    let KnockOutState::Down { remaining } = puppet.ko else {
        return false;
    };
    let known = puppet.model_params().and_then(|p| clips.get(p));
    let (Some((clips, lerp)), false) = (known, puppet.fixed_mount) else {
        // A model that was not read: it only stands and waits.
        let remaining = remaining - dt;
        if remaining <= 0.0 {
            puppet.ko = KnockOutState::None;
            return false;
        }
        puppet.ko = KnockOutState::Down { remaining };
        settle_in_place(model, puppet, env, dt);
        return true;
    };
    let mut body = match puppet.ko_body.take() {
        Some(body) => body,
        None => {
            let sleep = (remaining - KNOCK_OUT_GET_UP_SECONDS).max(0.0);
            if !puppet.fall_down(clips, sleep) {
                puppet.ko = KnockOutState::None;
                return false;
            }
            puppet.ko_body.take().expect("it fell")
        }
    };
    puppet.locomotion.advance(dt);
    let mut left = (body.until - body.age - dt) + KNOCK_OUT_GET_UP_SECONDS;
    body.age += dt;
    let way = clips
        .limp_body()
        .and_then(|b| Some((b, b.fall(&body.clip)?)));
    if let Some(rise) = &mut body.rise {
        rise.age += dt;
        left = body.until - body.age;
        let part = (rise.age / lerp.max(f32::EPSILON)).clamp(0.0, 1.0);
        puppet.model_transform = between(&rise.from, &rise.to, part);
    } else if body.age < body.until {
        if let Some(fall) = body.fall.as_mut().filter(|_| !body.still) {
            let env = GroundEnv {
                physics: env.physics,
                nav: None,
                gravity: env.gravity,
                platforms: env.platforms,
                doors: env.doors,
                owned: env.owned,
            };
            let stretch = puppet.puppet_stretch();
            let (mut stands, mut foot) = (puppet.model_transform, puppet.position);
            body.still = !fall.carry(&env, way, &mut stands, &mut foot, stretch, dt);
            (puppet.model_transform, puppet.position) = (stands, foot);
        }
    } else if let Some((_, way)) = way {
        // It gets up where it lies.
        let turn = way.moved_at(body.age).1;
        let (facing, on_its_back) = stands_up(&puppet.model_transform, turn);
        let seed = puppet.entity.to_u64();
        let side = if on_its_back {
            direction::FORWARD
        } else {
            direction::BACKWARD
        };
        let wanted = puppet.knocked_selector(pose::KNOCKED_OUT, side);
        let clip = moving_anim::transition_clip(clips, &wanted, pose::STAND, seed);
        left = clip.as_ref().map_or(KNOCK_OUT_GET_UP_SECONDS, |(_, s)| {
            (s - GET_UP_TAIL).max(KNOCK_OUT_GET_UP_SECONDS)
        });
        if let Some((clip, seconds)) = clip {
            puppet.locomotion.play_once(clip, seconds);
        }
        puppet.ground = Ground::default();
        let limits = puppet.nav.settings.ground_limits(puppet.motion.as_ref());
        let foot = puppet.position;
        puppet.position = puppet.ground.resolve(env, &limits, foot, foot, dt);
        body.until = body.age + left;
        body.rise = Some(Rise {
            from: puppet.model_transform,
            to: Mat4::from_rotation_translation(
                Quat::from_rotation_y(heading_of(facing)),
                puppet.position,
            ),
            age: 0.0,
        });
    } else {
        // Its body never went limp: it is on its feet at once.
        left = 0.0;
    }
    let up = left <= 0.0;
    if up {
        let facing = super::puppet_forward(puppet);
        puppet.model_transform = Mat4::from_rotation_translation(
            Quat::from_rotation_y(heading_of(facing)),
            puppet.position,
        );
        puppet.locomotion.start_afresh();
        puppet.ko = KnockOutState::None;
        // What it was carried over is not speed of its own.
        puppet.death_motion.carried_to(puppet.position);
    } else {
        puppet.ko = KnockOutState::Down { remaining: left };
        puppet.ko_body = Some(body);
    }
    let (_, rotation, at) = puppet.model_transform.to_scale_rotation_translation();
    let transform = Transform::new(rotation.to_array(), at.to_array());
    let _ = model.set_world_transform(puppet.entity, transform);
    !up
}

/// Which way a puppet faces when it gets up, whose model lies at `model` with its body turned in it by `turn`, and
/// whether it lies on its back.
fn stands_up(model: &Mat4, turn: Quat) -> (Vec3, bool) {
    let (_, rotation, _) = model.to_scale_rotation_translation();
    let body = rotation * turn;
    let on_its_back = (body * Vec3::NEG_Z).y > 0.0;
    let head = body * Vec3::Y;
    let along = Vec3::new(head.x, 0.0, head.z);
    if along.length() < LIES {
        return (
            direction_of(heading_of(rotation * Vec3::NEG_Z)),
            on_its_back,
        );
    }
    let facing = if on_its_back { -along } else { along };
    (facing.normalize(), on_its_back)
}

/// The placement `part` of the way from `a` to `b`.
fn between(a: &Mat4, b: &Mat4, part: f32) -> Mat4 {
    let (_, from, at) = a.to_scale_rotation_translation();
    let (_, to, end) = b.to_scale_rotation_translation();
    Mat4::from_rotation_translation(from.slerp(to, part).normalize(), at.lerp(end, part))
}

#[cfg(test)]
#[path = "entities_knock_out_tests.rs"]
mod tests;
