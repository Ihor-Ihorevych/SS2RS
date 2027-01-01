//! The player seen from behind (roadmap T09-222, [`crate::third_person`]): the view key, the
//! camera with its wall probe, and the aim of the shots while the view is on.

use ss2_core::math::{Quat, Vec3};
use ss2_physics::ballistics;
use ss2_physics::controller::WaterPose;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_physics::spatial::Layers;
use ss2_render_api::Camera;
use ss2_vfs::Vfs;

use super::{Mode, PlaySession, VIEW_RAY_DISTANCE};
use crate::ride_cameras::RideCamera;
use crate::third_person::{
    self, AIM_START, BodyMotion, PLAYER_PARAMS, PROBE_RADIUS, PlayerCameras, WALL_GAP,
};

/// What the camera does not go through (T09-224): the level, and what a walking body stops at: doors, lifts and
/// fixed props. Not the characters: an enemy at the player's back would push the view into his neck.
fn stops_the_camera() -> QueryFilter {
    QueryFilter {
        mask: Layers::PLATFORM,
        ..QueryFilter::default()
    }
}

impl PlaySession {
    /// Read the player's camera parameters from his parameter file (`playerpuppet.ep`); without
    /// this call the retail values are used. T09-169: also the clips of his model, which time
    /// his getting on and off a ride.
    pub fn resolve_player_cameras(&mut self, vfs: &dyn Vfs) {
        self.player_cameras = PlayerCameras::read(vfs, PLAYER_PARAMS);
        self.rider_clips = crate::model_clips::ModelClips::shared(
            vfs,
            third_person::PLAYER_MODEL,
            &mut Default::default(),
        );
    }

    /// The view key ("3rd person view"): the view behind the player on or off.
    pub fn toggle_third_person(&mut self) {
        self.third_person.on = !self.third_person.on;
        self.third_person.ratio = 1.0;
    }

    /// Put the view behind the player on or off without the key: the profile's "Prefers third person view" (`en_bPrefersThirdPersonView`, T09-224)
    /// gives a level its first view this way.
    pub fn set_third_person(&mut self, on: bool) {
        if self.third_person.on != on {
            self.toggle_third_person();
        }
    }

    /// Whether the sniper rifle's scope is up ([`Self::set_sniper_zoom`]).
    #[must_use]
    pub fn is_zoomed(&self) -> bool {
        self.zoom_fov_multiplier != 1.0
    }

    /// Whether the view key's flag is on (whatever is drawn now).
    #[must_use]
    pub fn third_person(&self) -> bool {
        self.third_person.on
    }

    /// Whether the view is drawn from behind the player on foot now: the flag is on, he lives,
    /// walks (not riding, not flying) and the sniper rifle is not zoomed (it forces the first
    /// person while it is).
    #[must_use]
    pub fn renders_in_third_person(&self) -> bool {
        self.third_person.on
            && self.vitals.is_alive()
            && self.mode == Mode::Walk
            && self.drive.is_none()
            && self.riding().is_none()
            && self.zoom_fov_multiplier == 1.0
    }

    /// Whether the player's own body is in the picture his machine draws now: the view is behind him, on his dead
    /// body, or a script's camera is the view (T09-869). A picture leaves out only the body whose eyes it is seen
    /// with, and during a scene those are the camera's.
    #[must_use]
    pub fn shows_own_body(&self) -> bool {
        let scene = self.gameplay.current_camera();
        self.renders_in_third_person()
            || self.shows_dead_body()
            || scene.is_some_and(|camera| camera.clip_known)
    }

    /// Keep the look within what the camera behind the player allows, while the view is there (T13-003d).
    pub(super) fn limit_the_look(&mut self) {
        if self.renders_in_third_person() {
            let RideCamera {
                min_pitch,
                max_pitch,
                ..
            } = self.player_cameras.camera;
            self.camera.clamp_pitch(min_pitch, max_pitch);
        }
    }

    /// The point the third-person camera looks from and where it would be with nothing in the way.
    fn third_person_rig(&self) -> (Vec3, Vec3) {
        let eye = self.camera.camera();
        // Over his eyes (`GetViewOrigin`), not his feet (T09-230).
        self.player_cameras
            .place(eye.position, eye.forward(), self.camera.pitch())
    }

    /// The fraction of the way from `target` to `wanted` at which a camera stops short of the
    /// geometry in its way (a sphere of [`PROBE_RADIUS`] swept along, [`WALL_GAP`] short of what it
    /// meets); `None` for a clear way. The rule of both the view behind the player and a ride's.
    pub(super) fn camera_hit(&self, target: Vec3, wanted: Vec3) -> Option<f32> {
        let length = (wanted - target).length();
        if length <= f32::EPSILON {
            return None;
        }
        ballistics::sweep_hit(
            &self.physics,
            PROBE_RADIUS,
            target,
            wanted,
            &stops_the_camera(),
        )
        .ok()
        .flatten()
        .map(|h| ((h.distance - WALL_GAP).max(0.0) / length).min(1.0))
    }

    /// One step of the view behind the player (`dt` seconds): the wall probe moves the camera in
    /// or out, and the aim ray finds the point aimed at.
    pub(super) fn step_third_person(&mut self, dt: f32) {
        self.third_person.air_time = if self.walker.grounded {
            0.0
        } else {
            self.third_person.air_time + dt.max(0.0)
        };
        if self.riding().is_some() {
            // The ride's camera eases by the same rule (T09-224).
            self.step_ride_camera(dt);
            return;
        }
        if self.step_follow_camera(dt) {
            return;
        }
        if !self.renders_in_third_person() {
            self.third_person.ratio = 1.0;
            return;
        }
        self.limit_the_look();
        let (target, wanted) = self.third_person_rig();
        let hit = self.camera_hit(target, wanted);
        self.third_person.ratio = third_person::pulled_in(self.third_person.ratio, hit, dt);
        // The aim ray, from the camera this step draws: it stops at whatever a shot would hit (T09-224), or
        // the shots at an enemy with the wall far behind him would pass under the crosshair.
        let camera = self.third_person_camera();
        let eye = self.camera.position();
        let forward = camera.forward();
        let start = camera.position + forward * ((camera.position - eye).length() * AIM_START);
        if let Some(hit) = Ray::new(start, forward).and_then(|ray| {
            self.physics
                .raycast(&ray, VIEW_RAY_DISTANCE, &ballistics::ignore_collider(None))
        }) {
            self.third_person.aim_distance = hit.distance;
        }
    }

    /// The camera behind the player (no field of view applied): at the probe's fraction of the
    /// way from the point it looks from, looking the way the player looks.
    pub(super) fn third_person_camera(&self) -> Camera {
        let mut camera = self.camera.camera();
        let (target, wanted) = self.third_person_rig();
        camera.position = target + (wanted - target) * self.third_person.ratio;
        camera
    }

    /// Where the shots go from (the eye) and which way, while the view is behind the player: the
    /// look's heading at the pitch that meets the point the camera's ray stopped at
    /// ([`third_person::aim_pitch`]); in the first person, [`Self::camera`].
    #[must_use]
    pub fn aim_camera(&self) -> Camera {
        let mut eye = self.camera.camera();
        if !self.renders_in_third_person() {
            return eye;
        }
        let camera = self.third_person_camera();
        let forward = camera.forward();
        let start =
            camera.position + forward * ((camera.position - eye.position).length() * AIM_START);
        let distance = self
            .third_person
            .aim_distance
            .max(self.player_cameras.min_miss_aim);
        let point = start + forward * distance;
        if let Some(pitch) = third_person::aim_pitch(eye.position, point) {
            eye.rotation = Quat::from_rotation_y(self.camera.yaw()) * Quat::from_rotation_x(pitch);
        }
        eye
    }

    /// How the player's body stands or moves this step, for its animation
    /// ([`third_person::BodyAnimation`]): `tools` are the character tools in his hands.
    #[must_use]
    pub fn body_motion(&self, tools: Vec<String>) -> BodyMotion {
        let water = self.walker.pose();
        let in_air = third_person::in_air(self.third_person.air_time, self.walker.velocity.y);
        BodyMotion {
            velocity: self.walker.velocity,
            yaw: self.camera.yaw(),
            pose: third_person::body_pose(
                self.walker.crouched(),
                water == WaterPose::Swim,
                water == WaterPose::Dive,
                in_air,
            ),
            tools,
            fell: (!self.vitals.is_alive()).then_some(self.fell),
        }
    }

    /// One tick of a dead player's body (T09-783): where its model stands, without its stretch.
    pub fn step_player_corpse(
        &self,
        corpse: &mut crate::entities::PlayerCorpse,
        body: &crate::third_person::BodyAnimation,
        stretch: f32,
        dt: f32,
    ) -> ss2_core::math::Mat4 {
        let owned = self.gameplay.owned_part_ids();
        let env = crate::ground::GroundEnv {
            physics: &self.physics,
            nav: None,
            gravity: self.scene.gravity.y.abs(),
            platforms: true,
            doors: &[],
            owned: &owned,
        };
        corpse.step(&env, body.limp_way(), stretch, dt)
    }

    /// Where the player's body model is drawn: his feet, turned to the look's heading, as far on as the view is
    /// (`drawn_ahead`).
    #[must_use]
    pub fn body_placement(&self) -> (Vec3, f32) {
        (self.walker.position + self.drawn_ahead(), self.camera.yaw())
    }
}

#[cfg(test)]
#[path = "play_third_person_tests.rs"]
mod tests;
