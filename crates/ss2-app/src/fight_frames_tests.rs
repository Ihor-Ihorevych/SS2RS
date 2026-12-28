//! Offscreen frames of fights on real levels (roadmap T04-054; data and GPU gated, `SS2_FRAMES_OUT` keeps the PNGs):
//! the same steps the interactive app takes each frame (the play session, the fight's effects, the particle system,
//! the puppets' poses), then a picture from a chosen camera, with the effects and without them.

use std::sync::Arc;

use ss2_core::math::{Quat, Vec2, Vec3};
use ss2_game::combat_fx::BurningPuppet;
use ss2_game::play::{PlayInput, PlaySession};
use ss2_render::{RenderError, Renderer};
use ss2_render_api::Camera;
use ss2_render_api::particles::ParticleFrame;
use ss2_sim::{Record, RecordValue, Transform};

use super::{GameData, SKY, WorldUpload, pose_attachments, pose_skinned, upload};
use crate::particles_view::LevelParticles;
use crate::puppet_render::{self, PuppetDraws, PuppetModelCache};
use crate::test_frames::differing_pixels;

const DT: f32 = 1.0 / 60.0;
const KLEER: &str = "Content/SeriousSam2/Databases/Puppets/Enemies/Kleer.ep";
const ZOMBIE: &str = "Content/SeriousSam2/Databases/Puppets/Enemies/ZombieSoldier.ep";
const SIZE: (u32, u32) = (640, 360);

pub(super) struct Stage {
    pub(super) game: GameData,
    pub(super) renderer: Renderer,
    pub(super) uploaded: WorldUpload,
    pub(super) session: PlaySession,
    pub(super) cache: PuppetModelCache,
    pub(super) draws: PuppetDraws,
    pub(super) anims: crate::script_anim::ScriptDraw,
    pub(super) particles: LevelParticles,
    projectiles: crate::projectile_render::ProjectileModels,
    /// Projectiles to draw that the game does not have, for pictures.
    pub(super) extra_views: Vec<ss2_game::combat_fx::ProjectileView>,
    /// How many projectiles had a body in the last picture.
    pub(super) drawn: usize,
    pub(super) time: f32,
    /// Seconds spent in the effects' own steps, and how many frames.
    pub(super) effect_seconds: f64,
    pub(super) frames: u32,
    /// Sam's body, drawn while the view is behind him (T09-222), and the weapons in his hands.
    pub(super) body: puppet_render::PlayerBody,
    pub(super) hands: (Option<u16>, Option<u16>),
    /// The power-ups that are seen on him (T04-164).
    pub(super) power_ups: Vec<ss2_game::items::PowerUpIndex>,
}

impl Stage {
    /// The level `level` as the app plays it; `None` without a GPU adapter.
    pub(super) fn new(level: &str) -> Option<Self> {
        Self::new_sized(level, SIZE, |_| {})
    }

    /// [`Stage::new`] with pictures of `size`, and the renderer set by `settings` before the level is sent to it (a change
    /// of the samples drops the world).
    pub(super) fn new_sized(
        level: &str,
        size: (u32, u32),
        settings: impl FnOnce(&mut Renderer),
    ) -> Option<Self> {
        match Renderer::new_offscreen((16, 16)) {
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return None;
            }
            Err(e) => panic!("{e}"),
            Ok(_) => {}
        }
        let game = GameData::open(&super::data_dir(None).unwrap()).unwrap();
        let info = game.find(level).expect("the level").clone();
        let scene = game.load(&info, &mut |_| {}).unwrap();
        let physics = ss2_world::collision::build_static(&scene).unwrap();
        let mut session = PlaySession::new(scene.clone(), physics);
        let wld = game.vfs().read(&info.wld).unwrap();
        session.spawn_gameplay_entities(&wld).unwrap();
        session.resolve_enemy_attacks(game.vfs());
        let mut renderer = Renderer::new_offscreen(size).unwrap();
        settings(&mut renderer);
        let uploaded = upload(&mut renderer, &scene).unwrap();
        renderer.set_world(uploaded.static_batches.clone()).unwrap();
        let mut particles = LevelParticles::load(session.gameplay(), game.vfs());
        let started = std::time::Instant::now();
        particles.load_fight(&scene, session.gameplay(), game.vfs());
        eprintln!(
            "fight effects read in {:.0} ms",
            started.elapsed().as_secs_f64() * 1e3
        );
        let mut stage = Self {
            game,
            renderer,
            uploaded,
            session,
            cache: PuppetModelCache::new(),
            draws: PuppetDraws::default(),
            anims: crate::script_anim::ScriptDraw::default(),
            particles,
            projectiles: crate::projectile_render::ProjectileModels::default(),
            extra_views: Vec::new(),
            drawn: 0,
            time: 0.0,
            effect_seconds: 0.0,
            frames: 0,
            body: puppet_render::PlayerBody::default(),
            hands: (None, None),
            power_ups: Vec::new(),
        };
        stage.puppets();
        Some(stage)
    }

    /// Rebuild and pose the puppets' draws.
    fn puppets(&mut self) {
        let (mut draws, puppet_draws, _) = puppet_render::rebuild(
            &mut self.renderer,
            self.game.vfs(),
            self.session.gameplay(),
            &mut self.cache,
            self.uploaded.base_skinned.len(),
            self.time,
        );
        let looks = self
            .cache
            .load_power_ups(&mut self.renderer, self.game.vfs());
        self.body.has_power_ups(looks, self.power_ups.clone());
        self.body.add(
            &mut self.renderer,
            self.game.vfs(),
            &mut self.cache,
            &mut draws,
        );
        self.draws = puppet_draws;
        draws.send(&mut self.renderer).unwrap();
        pose_skinned(&mut self.renderer, self.session.scene(), self.time).unwrap();
        self.body
            .update(
                &mut self.renderer,
                self.game.vfs(),
                &mut self.cache,
                &self.session,
                self.hands,
                f64::from(self.time),
            )
            .unwrap();
        puppet_render::pose(
            &mut self.renderer,
            &mut self.draws,
            &self.cache,
            self.session.gameplay(),
            &mut self.anims.anims,
            self.time,
        )
        .unwrap();
        // The puppets' held models and the projectiles' bodies, with the world, as the app sends them.
        let mut held = puppet_render::attachment_batches(&self.draws, &self.cache, self.time);
        held.extend(
            self.body
                .tool_batches(&self.cache, self.session.hands_busy()),
        );
        let bodies = self.projectiles.draw(
            &mut self.renderer,
            self.game.vfs(),
            self.session
                .projectiles()
                .views()
                .chain(self.extra_views.iter().copied()),
        );
        self.drawn = bodies.drawn;
        self.renderer.set_moving_refraction(&bodies.glass).unwrap();
        held.extend(bodies.batches);
        let mut glow = bodies.glow;
        glow.extend(self.body.flash_glow(
            &mut self.renderer,
            self.game.vfs(),
            &mut self.cache,
            self.time,
        ));
        self.particles.set_bodies(glow);
        pose_attachments(
            &mut self.renderer,
            self.session.scene(),
            &mut self.uploaded,
            &Arc::default(),
            held,
            self.time,
        )
        .unwrap();
        // T09-169: in a ride he sits on its seat, as the ride is posed.
        if let Some(pose) = self.session.rider_pose() {
            self.body
                .update_riding(
                    &mut self.renderer,
                    &self.cache,
                    &self.draws,
                    &self.session,
                    &pose,
                    f64::from(self.time),
                )
                .unwrap();
        }
    }

    /// One frame of play and of the effects, seen from `eye`.
    pub(super) fn tick(&mut self, input: &PlayInput, eye: Vec3) {
        self.session.update(input, DT);
        self.time += DT;
        let events = self.session.take_combat_fx();
        let started = std::time::Instant::now();
        {
            let (draws, cache, time) = (&self.draws, &self.cache, self.time);
            let bones =
                |p: &BurningPuppet| puppet_render::bone_positions(draws, cache, p.entity, time);
            let fight = crate::combat_particles::Fight {
                events,
                projectiles: self.session.projectiles().views().collect(),
                burning: self.session.burning_puppets(),
                bones: &bones,
            };
            self.particles.fight(fight, self.game.vfs());
            if let Some(looks) = cache.power_ups() {
                let me = std::iter::once((self.session.local_player(), &self.body));
                let sparks = crate::power_up_look::sparks(looks, me);
                self.particles.follow_power_ups(&sparks, self.game.vfs());
            }
        }
        self.particles.update(self.session.gameplay_mut(), DT, eye);
        self.effect_seconds += started.elapsed().as_secs_f64();
        self.frames += 1;
    }

    pub(super) fn run(&mut self, seconds: f32, eye: Vec3) {
        for _ in 0..(seconds / DT).round().max(1.0) as u32 {
            self.tick(&PlayInput::default(), eye);
        }
    }

    /// Turn the player to look along `forward`.
    pub(super) fn aim(&mut self, forward: Vec3) {
        let forward = forward.normalize();
        let sensitivity = ss2_game::freefly::FreeFlyConfig::default().sensitivity;
        for _ in 0..4 {
            let now = self.session.camera().forward();
            let yaw = |f: Vec3| (-f.x).atan2(-f.z);
            let pitch = |f: Vec3| f.y.clamp(-1.0, 1.0).asin();
            let mut turn = yaw(forward) - yaw(now);
            turn -= std::f32::consts::TAU * (turn / std::f32::consts::TAU).round();
            let look = Vec2::new(-turn, -(pitch(forward) - pitch(now))) / sensitivity;
            self.session.update(
                &PlayInput {
                    look,
                    ..PlayInput::default()
                },
                0.0,
            );
        }
    }

    pub(super) fn fire(&mut self, weapon: u16) {
        self.session
            .fire_weapon_shot(weapon, 0.0, 1, false, self.game.vfs(), &mut [])
            .unwrap();
    }

    /// The picture from `camera`, with the particles or without; kept as `name.png` when asked.
    pub(super) fn picture(&mut self, camera: &Camera, name: &str, particles: bool) -> Vec<u8> {
        self.puppets();
        if particles {
            self.particles.draw(
                &mut self.renderer,
                Some(self.game.vfs()),
                camera,
                &Default::default(),
            );
        } else {
            self.renderer
                .set_particles(&ParticleFrame::default())
                .unwrap();
        }
        self.renderer
            .set_fog(self.session.scene().fog_at(camera.position))
            .unwrap();
        let image = self
            .renderer
            .render_world_to_image(camera, None, SKY)
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let dir = std::env::var_os("SS2_FRAMES_OUT")
            .map_or_else(|| temp.path().to_path_buf(), std::path::PathBuf::from);
        let out = dir.join(format!("{name}.png"));
        crate::screenshot::save_png(&out, &image).unwrap();
        crate::test_frames::read_png(&out)
    }

    /// Where the level's geometry is first met from `from` along `direction`.
    pub(super) fn wall(&self, from: Vec3, direction: Vec3, far: f32) -> Option<f32> {
        let scene = self.session.scene();
        let physics = ss2_world::collision::build_static(scene).unwrap();
        ss2_physics::ballistics::ray_hit(
            &physics,
            from,
            direction.normalize(),
            far,
            &ss2_physics::ballistics::ignore_collider(None),
        )
        .map(|h| h.distance)
    }

    /// A level heading from the player's eye along which the level is first met between `near` and `far` metres
    /// when looking `down` radians below the horizon.
    pub(super) fn open_heading(&self, down: f32, near: f32, far: f32) -> Option<(Vec3, f32)> {
        let eye = self.session.camera().position;
        (0..72).find_map(|i| {
            let yaw = i as f32 * 5.0_f32.to_radians();
            let f = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-down) * Vec3::NEG_Z;
            let d = self.wall(eye, f, far)?;
            (d >= near).then_some((f, d))
        })
    }

    /// A puppet of the kind `params` standing at `at` with `health`.
    pub(super) fn puppet(
        &mut self,
        id: u32,
        params: &str,
        at: Vec3,
        health: i64,
    ) -> ss2_sim::EntityId {
        let record = Record {
            placement: Some(Transform::from_translation([at.x, at.y, at.z])),
            ..Record::new(id, "SLeggedCharacterEntity")
        }
        .member("CEntity", "1", RecordValue::Int(id.into()))
        .member(
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::File(params.into()),
        )
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(health))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(health))
        .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
        // No behaviour file: it only stands there to be looked at.
        .member(
            "SPuppetProperties",
            "ep_pcbCharacterBehavior",
            RecordValue::Ref(None),
        );
        let report = self.session.gameplay_mut().spawn_records(&[record]);
        let entity = report.entities[0].1.expect("the puppet spawned");
        self.session.resolve_enemy_attacks(self.game.vfs());
        self.puppets();
        let spawned = self.session.gameplay().puppet(entity).expect("a puppet");
        assert!(
            self.draws.has_model(entity),
            "{params} at {}",
            spawned.position
        );
        entity
    }
}

pub(super) fn looking(from: Vec3, at: Vec3) -> Camera {
    let forward = (at - from).normalize_or_zero();
    let yaw = (-forward.x).atan2(-forward.z);
    let pitch = forward.y.clamp(-1.0, 1.0).asin();
    Camera {
        position: from,
        rotation: Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch),
        ..Camera::default()
    }
}

/// `1_1_jungle`: a rocket into the ground ahead (its trail on the way, its explosion), shotgun pellets into the
/// ground, a Kleer set on fire by the flamer and then blown apart.
#[test]
fn a_fight_on_a_real_level_is_drawn() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let level = std::env::var("SS2_FIGHT_LEVEL").unwrap_or_else(|_| "1_1_jungle".into());
    let Some(mut stage) = Stage::new(&level) else {
        return;
    };
    // The walker settles on the ground.
    let eye = stage.session.camera().position;
    stage.run(1.0, eye);
    let eye = stage.session.camera().position;

    // A rocket.
    let (aim, distance) = stage
        .open_heading(0.12, 14.0, 60.0)
        .expect("an open heading with ground ahead");
    eprintln!("rocket: from {eye} along {aim}, {distance:.1} m to the level");
    stage.aim(aim);
    let side = aim.cross(Vec3::Y).normalize();
    let target = eye + aim * distance;
    stage.fire(6);
    stage.run(0.35_f32.min(distance / 30.0 * 0.7), eye);
    let head = stage
        .session
        .projectiles()
        .views()
        .next()
        .map(|v| v.position);
    let mid = eye.lerp(head.unwrap_or(target), 0.6);
    let from = [side, -side]
        .into_iter()
        .map(|s| mid + s * 7.0 + Vec3::Y * 1.5)
        .find(|p| {
            let d = mid - *p;
            stage.wall(*p, d, d.length()).is_none()
        })
        .unwrap_or(eye + side * 1.5 + Vec3::Y);
    let cam = looking(from, mid);
    let with = stage.picture(&cam, "rocket_trail", true);
    let without = stage.picture(&cam, "rocket_trail_none", false);
    let trail = differing_pixels(&with, &without);
    let first = stage.picture(
        &stage.session.rendered_camera(16.0 / 9.0),
        "rocket_trail_eye",
        true,
    );
    drop(first);
    // To the burst.
    let mut steps = 0;
    while !stage.session.projectiles().is_empty() && steps < 300 {
        stage.tick(&PlayInput::default(), eye);
        steps += 1;
    }
    stage.run(0.12, eye);
    let from = [side, -side]
        .into_iter()
        .map(|s| target - aim * 7.0 + s * 4.0 + Vec3::Y * 2.5)
        .find(|p| {
            let d = target + Vec3::Y * 0.5 - *p;
            stage.wall(*p, d, d.length() - 0.5).is_none()
        })
        .unwrap_or(target - aim * 9.0 + Vec3::Y * 3.0);
    let cam = looking(from, target + Vec3::Y * 0.5);
    let with = stage.picture(&cam, "rocket_explosion", true);
    let without = stage.picture(&cam, "rocket_explosion_none", false);
    let explosion = differing_pixels(&with, &without);
    let cam = stage.session.rendered_camera(16.0 / 9.0);
    stage.picture(&cam, "rocket_explosion_eye", true);
    stage.run(0.5, eye);
    stage.picture(&cam, "rocket_explosion_eye_later", true);
    stage.run(6.0, eye);

    // Shotgun pellets into the ground a few metres ahead.
    let (aim, distance) = stage
        .open_heading(0.3, 3.0, 12.0)
        .expect("ground a few metres ahead");
    stage.aim(aim);
    stage.fire(3);
    stage.run(0.1, eye);
    let target = eye + aim * distance;
    let cam = looking(eye + aim.cross(Vec3::Y).normalize() * 1.0, target);
    let with = stage.picture(&cam, "wall_impact", true);
    let without = stage.picture(&cam, "wall_impact_none", false);
    let impacts = differing_pixels(&with, &without);
    stage.run(4.0, eye);
    // And into a wall: the nearest the player faces at eye height.
    if let Some((aim, distance)) = stage.open_heading(0.0, 2.5, 12.0) {
        stage.aim(aim);
        stage.fire(3);
        stage.run(0.1, eye);
        let target = eye + aim * distance;
        let cam = looking(
            target - aim * 2.5 + aim.cross(Vec3::Y).normalize() * 0.8,
            target,
        );
        eprintln!("a wall {distance:.1} m ahead");
        stage.picture(&cam, "wall_impact_upright", true);
        stage.picture(&cam, "wall_impact_upright_none", false);
        stage.run(4.0, eye);
    }

    // A Kleer a few metres ahead, set on fire.
    let (aim, _) = stage
        .open_heading(0.0, 12.0, 200.0)
        .unwrap_or((aim, distance));
    let flat = Vec3::new(aim.x, 0.0, aim.z).normalize();
    let feet = stage.session.feet();
    let at = feet + flat * 7.0;
    let kleer = stage.puppet(900_001, KLEER, at, 10_000);
    stage.run(0.05, eye);
    for _ in 0..20 {
        let target = stage
            .session
            .gameplay()
            .puppet(kleer)
            .map(|p| p.position + Vec3::Y * 1.2)
            .expect("the Kleer");
        stage.aim(target - stage.session.camera().position);
        stage.fire(16);
        stage.run(0.05, eye);
        if stage
            .session
            .burning_puppets()
            .iter()
            .any(|b| b.flames >= 4)
        {
            break;
        }
    }
    // The flamer's own stream is gone a moment later; the flames on the puppet stay.
    stage.run(0.9, eye);
    let burning = stage.session.burning_puppets();
    eprintln!(
        "burning: {:?}; flames drawn {}",
        burning.iter().map(|b| b.flames).collect::<Vec<_>>(),
        stage.particles.combat().live_flames()
    );
    let at = stage
        .session
        .gameplay()
        .puppet(kleer)
        .map_or(target, |p| p.position + Vec3::Y * 1.2);
    let eye_now = stage.session.camera().position;
    let toward = (at - eye_now).normalize();
    let cam = looking(
        at - toward * 4.0 + toward.cross(Vec3::Y).normalize() * 1.0,
        at,
    );
    let with = stage.picture(&cam, "burning_enemy", true);
    let without = stage.picture(&cam, "burning_enemy_none", false);
    let flames = differing_pixels(&with, &without);

    // A pellet hit on flesh: a zombie, shot once.
    {
        stage.run(8.0, eye);
        let (aim, _) = stage
            .open_heading(0.0, 12.0, 200.0)
            .expect("an open heading");
        let flat = Vec3::new(aim.x, 0.0, aim.z).normalize();
        let at = stage.session.feet() + flat * 5.0 - flat.cross(Vec3::Y) * 1.5;
        let zombie = stage.puppet(900_003, ZOMBIE, at, 10_000);
        stage.run(0.2, eye);
        let at = stage
            .session
            .gameplay()
            .puppet(zombie)
            .map(|p| p.position + Vec3::Y * 1.1)
            .expect("the zombie");
        stage.aim(at - stage.session.camera().position);
        stage.fire(3);
        stage.run(0.08, eye);
        let toward = (at - stage.session.camera().position).normalize();
        let cam = looking(
            at - toward * 3.0 + toward.cross(Vec3::Y).normalize() * 1.2,
            at,
        );
        stage.picture(&cam, "enemy_hit", true);
        stage.picture(&cam, "enemy_hit_none", false);
    }

    // Blown apart: a second one with next to no health, shot.
    stage.run(8.0, eye);
    let eye_now = stage.session.camera().position;
    let (aim, _) = stage
        .open_heading(0.0, 12.0, 200.0)
        .unwrap_or((aim, distance));
    let flat = Vec3::new(aim.x, 0.0, aim.z).normalize();
    let side_of = flat.cross(Vec3::Y);
    let victim = stage.puppet(
        900_002,
        KLEER,
        stage.session.feet() + flat * 5.0 + side_of,
        1,
    );
    stage.run(0.2, eye);
    let at = stage
        .session
        .gameplay()
        .puppet(victim)
        .map(|p| p.position + Vec3::Y * 1.2)
        .expect("the second Kleer");
    let toward = (at - eye_now).normalize();
    let cam = looking(
        at - toward * 4.0 + toward.cross(Vec3::Y).normalize() * 1.0,
        at,
    );
    stage.picture(&cam, "death_before", true);
    let mut shots = 0;
    while stage.session.gameplay().puppet(victim).is_some() && shots < 20 {
        stage.aim(at - stage.session.camera().position);
        stage.fire(3);
        shots += 1;
        if stage.session.gameplay().puppet(victim).is_some() {
            stage.run(0.5, eye);
        }
    }
    stage.run(0.15, eye);
    let with = stage.picture(&cam, "death_burst", true);
    let without = stage.picture(&cam, "death_burst_none", false);
    let death = differing_pixels(&with, &without);
    stage.run(0.4, eye);
    stage.picture(&cam, "death_burst_later", true);

    eprintln!(
        "pixels differing with the effects: trail {trail}, explosion {explosion}, impacts {impacts}, \
         flames {flames}, death burst {death}; {} frames, {:.3} ms of effects a frame",
        stage.frames,
        stage.effect_seconds * 1e3 / f64::from(stage.frames)
    );
    assert!(trail > 50, "no trail: {trail}");
    assert!(explosion > 500, "no explosion: {explosion}");
    assert!(impacts > 50, "no impacts: {impacts}");
    assert!(flames > 200, "no flames: {flames}");
    assert!(death > 200, "no death burst: {death}");
    heavy(&mut stage);
}

/// Data-gated census: of the triangles that collide in real levels, how many carry a physical material (what a
/// pellet's hit plays), and which materials they are (`--nocapture` prints it).
#[test]
fn most_triangles_of_real_levels_have_a_physical_material() {
    let _dir = ss2_testkit::require_game_data!();
    let game = GameData::open(&super::data_dir(None).unwrap()).unwrap();
    for level in [
        "1_1_jungle",
        "2_1_swamp",
        "4_1_wasteland",
        "7_1_city_part_i",
    ] {
        let Some(info) = game.find(level) else {
            continue;
        };
        let scene = game.load(info, &mut |_| {}).unwrap();
        let (mut all, mut with) = (0usize, 0usize);
        let placed = scene
            .instances
            .iter()
            .filter(|i| i.collidable)
            .filter_map(|i| scene.models[i.model as usize].collision.as_ref())
            .chain(
                scene
                    .skinned_instances
                    .iter()
                    .filter(|i| i.collidable)
                    .filter_map(|i| scene.skinned_models[i.model as usize].collision.as_ref()),
            );
        for c in placed {
            all += c.indices.len() / 3;
            with += c.surfaces.triangles.iter().filter(|t| **t != 0).count();
        }
        let materials: Vec<String> = ss2_world::collision::physical_materials(&scene)
            .iter()
            .map(|p| p.rsplit('/').next().unwrap_or(p).to_string())
            .collect();
        println!("{level}: {with} of {all} colliding triangles have a material: {materials:?}");
        assert!(with * 2 > all, "{level}: {with} of {all}");
    }
}

/// A heavy fight: rockets and shotgun blasts as fast as they can be asked for among six burning Kleers; the cost of
/// the effects' own work a frame, and of drawing a frame with and without them.
fn heavy(stage: &mut Stage) {
    let (cam, peak, worst, frames, effects, flames) = heavy_scene(stage, |_, _| {});
    let mut time = |particles: bool| {
        stage.picture(&cam, "heavy_fight", particles);
        if particles {
            stage.particles.draw(
                &mut stage.renderer,
                Some(stage.game.vfs()),
                &cam,
                &Default::default(),
            );
        }
        let started = std::time::Instant::now();
        for _ in 0..30 {
            if particles {
                stage.particles.draw(
                    &mut stage.renderer,
                    Some(stage.game.vfs()),
                    &cam,
                    &Default::default(),
                );
            }
            stage
                .renderer
                .render_world_to_image(&cam, None, SKY)
                .unwrap();
        }
        started.elapsed().as_secs_f64() * 1e3 / 30.0
    };
    let without = time(false);
    let with = time(true);
    stage.picture(&cam, "heavy_fight", true);
    eprintln!(
        "heavy fight: {frames:.0} frames, effects {effects:.3} ms a frame (worst {:.3}), peak {peak} particles, \
         {} now, {flames} flames; a {}x{} frame with read-back {with:.2} ms with particles, {without:.2} ms without",
        worst * 1e3,
        stage.particles.live_particles(),
        SIZE.0,
        SIZE.1
    );
    assert!(peak > 500);
}

/// The fight of [`heavy`] up to its last frame: the camera, the most particles at once, the worst and the mean
/// seconds of the effects' own step, the frames it took, and the flames.
fn heavy_scene(
    stage: &mut Stage,
    mut each_frame: impl FnMut(&mut Stage, u32),
) -> (Camera, usize, f64, f64, f64, usize) {
    stage.run(10.0, stage.session.camera().position);
    let eye = stage.session.camera().position;
    let (aim, _) = stage
        .open_heading(0.0, 12.0, 200.0)
        .expect("an open heading");
    let flat = Vec3::new(aim.x, 0.0, aim.z).normalize();
    let side = flat.cross(Vec3::Y);
    let feet = stage.session.feet();
    // `SS2_FIGHT_ENEMIES`: how many stand in view (6 as the fight was made, rows of 6 behind each other).
    let count = std::env::var("SS2_FIGHT_ENEMIES")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(6);
    let kleers: Vec<_> = (0..count)
        .map(|i| {
            let (row, column) = (i / 6, (i % 6) as f32 - 2.5);
            let at = feet + flat * (7.0 + row as f32 * 2.5) + side * column * 2.0;
            stage.puppet(900_100 + i, KLEER, at, 1_000_000)
        })
        .collect();
    let mut peak = 0;
    let (mut worst, started_frames, started_seconds) = (0.0f64, stage.frames, stage.effect_seconds);
    for frame in 0..240u32 {
        let kleer = kleers[(frame / 8) as usize % kleers.len()];
        let at = stage.session.gameplay().puppet(kleer).map(|p| p.position);
        if let Some(at) = at {
            stage.aim(at + Vec3::Y - stage.session.camera().position);
        }
        match frame % 8 {
            0 => stage.fire(16),
            2 => stage.fire(3),
            4 if frame % 24 == 4 => stage.fire(6),
            _ => {}
        }
        let before = stage.effect_seconds;
        stage.tick(&PlayInput::default(), eye);
        worst = worst.max(stage.effect_seconds - before);
        peak = peak.max(stage.particles.live_particles());
        each_frame(stage, frame);
    }
    let frames = f64::from(stage.frames - started_frames);
    let effects = (stage.effect_seconds - started_seconds) * 1e3 / frames;
    let flames = stage.particles.combat().live_flames();
    let cam = stage.session.rendered_camera(16.0 / 9.0);
    (cam, peak, worst, frames, effects, flames)
}

/// The shadows of the puppets as the game draws them (`SS2_FIGHT_SHADOWS`): the outline pass is drawn into the renderer, as it
/// is before every picture, and the quads that lay the shadows on the level come back.
fn shadows(
    stage: &mut Stage,
    blob_shadows: &mut crate::blob_shadow::BlobShadows,
    quality: Option<ss2_render_api::quality::ShadowQuality>,
    cam: &Camera,
) -> Option<Vec<crate::projectile_render::GlowRun>> {
    let quality = quality?;
    let casters = stage
        .draws
        .shadow_casters(&stage.cache, stage.session.gameplay());
    let world = stage.session.collision_world();
    let ground = crate::blob_shadow::ground_in(world);
    let (draws, cache, time) = (&stage.draws, &stage.cache, stage.time);
    let pose = |who| match who {
        crate::blob_shadow::Character::Puppet(id) => draws.pose_of(cache, id, time),
        crate::blob_shadow::Character::Player(_) => None,
    };
    let outlines =
        crate::outline_shadow::style(quality).map(|style| crate::blob_shadow::Outlines {
            style,
            world,
            pose: &pose,
        });
    Some(blob_shadows.runs(
        &mut stage.renderer,
        &casters,
        (&ground, stage.session.gameplay().scenery_revision()),
        cam,
        16.0 / 9.0,
        outlines.as_ref(),
    ))
}

/// A tool, not a test (T04-156): the GPU time of each pass at a busy moment of the fight of [`heavy`], at the size of a
/// real window, which stills of a level's start do not show (effects, burning characters, shots). It does nothing unless
/// `SS2_FIGHT_GPU` is set (to the level, `1_1_jungle` for `1`); `SS2_FIGHT_SIZE` (`1920x1080`), `SS2_FIGHT_AA` (`fxaa`,
/// `4` for four samples, `0`), `SS2_FIGHT_SCALE` (the render scale, 1) and `SS2_GPU_POWER` (`low`: the built-in chip)
/// choose the rest. Every 20th frame of the fight from the 40th is drawn 12 times as it stands; each prints the live
/// particles and the fastest tenth of every pass; the picture of the one with the most particles is kept as
/// `gpu_fight.png` in `SS2_FRAMES_OUT`.
#[test]
#[ignore = "a measuring tool: needs SS2_FIGHT_GPU and the game's data"]
fn gpu_time_of_a_busy_fight() {
    let Ok(level) = std::env::var("SS2_FIGHT_GPU") else {
        return;
    };
    let level = if level == "1" {
        "1_1_jungle".into()
    } else {
        level
    };
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let size = std::env::var("SS2_FIGHT_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((1920, 1080));
    let Some(mut stage) = Stage::new_sized(&level, size, |renderer| {
        let aa = std::env::var("SS2_FIGHT_AA").unwrap_or_else(|_| "fxaa".into());
        match aa.as_str() {
            "fxaa" => {
                renderer.set_msaa(1);
                renderer.set_fxaa(true);
            }
            n => {
                renderer.set_fxaa(false);
                renderer.set_msaa(n.parse().expect("SS2_FIGHT_AA: fxaa or a sample count"));
            }
        }
        if let Some(scale) = std::env::var("SS2_FIGHT_SCALE")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            renderer.set_render_scale(scale);
        }
    }) else {
        return;
    };
    assert!(stage.renderer.set_gpu_timing(true), "no timestamp queries");
    let mut best: Option<usize> = None;
    let mut blob_shadows = crate::blob_shadow::BlobShadows::default();
    let shadow_quality = std::env::var("SS2_FIGHT_SHADOWS")
        .ok()
        .filter(|v| !v.is_empty())
        .map(|v| match v.as_str() {
            "low" => ss2_render_api::quality::ShadowQuality::Low,
            "medium" => ss2_render_api::quality::ShadowQuality::Medium,
            _ => ss2_render_api::quality::ShadowQuality::High,
        });
    heavy_scene(&mut stage, |stage, frame| {
        if frame < 40 || frame % 20 != 0 {
            return;
        }
        stage.puppets();
        let cam = stage.session.rendered_camera(16.0 / 9.0);
        let runs = shadows(stage, &mut blob_shadows, shadow_quality, &cam);
        if let Some(runs) = runs {
            stage.particles.set_shadows(runs);
        }
        stage.particles.draw(
            &mut stage.renderer,
            Some(stage.game.vfs()),
            &cam,
            &Default::default(),
        );
        stage
            .renderer
            .set_fog(stage.session.scene().fog_at(cam.position))
            .unwrap();
        while stage.renderer.prepare_pipelines() {}
        let mut passes: Vec<(String, Vec<f64>)> = Vec::new();
        let mut frames: Vec<f64> = Vec::new();
        for _ in 0..12 {
            shadows(stage, &mut blob_shadows, shadow_quality, &cam);
            stage
                .renderer
                .render_world_to_image(&cam, None, SKY)
                .unwrap();
            for pass in stage.renderer.gpu_pass_times().unwrap_or_default() {
                let Some(ms) = pass.ms else { continue };
                match passes.iter_mut().find(|(name, _)| *name == pass.name) {
                    Some((_, times)) => times.push(ms),
                    None => passes.push((pass.name.clone(), vec![ms])),
                }
            }
            frames.extend(stage.renderer.gpu_frame_ms());
        }
        frames.sort_by(f64::total_cmp);
        let whole = frames.get(frames.len() / 10).copied().unwrap_or(0.0);
        let mut total = 0.0;
        let mut line = String::new();
        for (name, times) in &mut passes {
            times.sort_by(f64::total_cmp);
            let ms = times[times.len() / 10];
            total += ms;
            line += &format!(" {name} {ms:.2}");
        }
        let live = stage.particles.live_particles();
        eprintln!(
            "FIGHT frame {frame}: {live} particles, total {total:.2} ms, first to last command {whole:.2} ms |{line}"
        );
        if std::env::var_os("SS2_FIGHT_CPU").is_some() {
            // What the processor spends on a frame: no read-back, no wait for the picture (it is made best on a card that
            // is not the slow part, `SS2_GPU_POWER=high`).
            stage.renderer.set_offscreen_frames(true);
            stage.renderer.set_gpu_timing(false);
            let none = ss2_ui::DrawList::default();
            for _ in 0..10 {
                shadows(stage, &mut blob_shadows, shadow_quality, &cam);
                stage.renderer.render_world(&cam, &none, SKY).unwrap();
            }
            stage.renderer.finish_gpu_work();
            let started = std::time::Instant::now();
            for _ in 0..60 {
                shadows(stage, &mut blob_shadows, shadow_quality, &cam);
                stage.renderer.render_world(&cam, &none, SKY).unwrap();
            }
            let cpu = started.elapsed().as_secs_f64() * 1e3 / 60.0;
            stage.renderer.finish_gpu_work();
            eprintln!("FIGHT frame {frame}: the processor takes {cpu:.2} ms a frame");
            // The same frames one after another on a chip that is the slow part: the time between two of them is the
            // GPU's, and what the frame's own timestamps say it is shows what the wait on the processor's side adds.
            stage.renderer.set_gpu_timing(true);
            for _ in 0..10 {
                shadows(stage, &mut blob_shadows, shadow_quality, &cam);
                stage.renderer.render_world(&cam, &none, SKY).unwrap();
            }
            stage.renderer.finish_gpu_work();
            let started = std::time::Instant::now();
            let mut gpu = Vec::new();
            for _ in 0..60 {
                shadows(stage, &mut blob_shadows, shadow_quality, &cam);
                stage.renderer.render_world(&cam, &none, SKY).unwrap();
                gpu.extend(stage.renderer.gpu_frame_ms());
            }
            stage.renderer.finish_gpu_work();
            let period = started.elapsed().as_secs_f64() * 1e3 / 60.0;
            gpu.sort_by(f64::total_cmp);
            eprintln!(
                "FIGHT frame {frame}: a frame every {period:.2} ms with timing on, the GPU's own median {:.2} ms",
                gpu.get(gpu.len() / 2).copied().unwrap_or(0.0)
            );
            stage.renderer.set_offscreen_frames(false);
            stage.renderer.set_gpu_timing(true);
        }
        if best.is_none_or(|n| live > n) {
            let image = stage
                .renderer
                .render_world_to_image(&cam, None, SKY)
                .unwrap();
            let dir = std::env::var_os("SS2_FRAMES_OUT")
                .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
            crate::screenshot::save_png(&dir.join("gpu_fight.png"), &image).unwrap();
            best = Some(live);
        }
    });
}

/// The muzzle flash on a real level (T04-050): the Colt, the double shotgun, the minigun and the plasma rifle at the
/// start of `1_1_jungle`, before the shot, in the shot's frame and a few frames later.
#[test]
fn a_shot_flashes_at_the_weapon_s_muzzle() {
    use crate::muzzle::{Muzzle, ViewModelSlots};
    use crate::viewmodel::{self, Posed, WeaponViewModel};

    /// One displayed frame of the weapon and its muzzle at `time`, as the app draws it.
    fn frame(
        stage: &mut Stage,
        model: &WeaponViewModel,
        muzzle: &mut Muzzle,
        time: f32,
        name: &str,
    ) -> Vec<u8> {
        let view = stage.session.view();
        stage
            .renderer
            .set_viewmodel(Some(viewmodel::pose(model, time, &view)))
            .unwrap();
        let posed = Posed { model, view };
        muzzle.update(&posed, time, None);
        muzzle.draw(
            &mut stage.renderer,
            Some(stage.game.vfs()),
            Some(&posed as &dyn ViewModelSlots),
            time,
        );
        let camera = stage.session.rendered_camera(16.0 / 9.0);
        stage.picture(&camera, name, true)
    }

    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let Some(mut stage) = Stage::new("1_1_jungle") else {
        return;
    };
    let eye = stage.session.camera().position;
    stage.run(1.0, eye);
    for (weapon, name) in [
        (12u16, "colt"),
        (3, "double_shotgun"),
        (5, "minigun"),
        (8, "plasma_rifle"),
    ] {
        let mut model =
            viewmodel::load_weapon_viewmodel(&mut stage.renderer, stage.game.vfs(), weapon)
                .expect("the weapon's view model");
        let mut muzzle = Muzzle::default();
        let start = stage.time;
        let before = frame(
            &mut stage,
            &model,
            &mut muzzle,
            start,
            &format!("muzzle_{name}_before"),
        );
        model.note_fired(start + DT, 0.0);
        let view = stage.session.view();
        muzzle.fired(
            &Posed {
                model: &model,
                view,
            },
            start + DT,
        );
        // The frame the animation's events fall due in, then the effects some frames on.
        let shot = frame(
            &mut stage,
            &model,
            &mut muzzle,
            start + DT,
            &format!("muzzle_{name}_shot"),
        );
        let mut later = Vec::new();
        for i in 2..=8 {
            later = frame(
                &mut stage,
                &model,
                &mut muzzle,
                start + DT * i as f32,
                &format!("muzzle_{name}_later"),
            );
        }
        let flash = differing_pixels(&before, &shot);
        let after = differing_pixels(&before, &later);
        eprintln!("{name}: {flash} pixels differ in the shot's frame, {after} seven frames later");
        assert!(flash > 300, "{name}: no flash: {flash}");
        // The cost of the muzzle's own work, firing twenty times a second for two seconds.
        let (mut spent, mut peak) = (0.0f64, 0usize);
        for i in 0..120u32 {
            let time = start + 1.0 + DT * i as f32;
            let view = stage.session.view();
            if i % 3 == 0 {
                model.note_fired(time, 0.0);
                muzzle.fired(
                    &Posed {
                        model: &model,
                        view,
                    },
                    time,
                );
            }
            let posed = Posed {
                model: &model,
                view,
            };
            let started = std::time::Instant::now();
            muzzle.update(&posed, time, None);
            muzzle.draw(
                &mut stage.renderer,
                Some(stage.game.vfs()),
                Some(&posed as &dyn ViewModelSlots),
                time,
            );
            spent += started.elapsed().as_secs_f64();
            peak = peak.max(muzzle.live_particles());
        }
        eprintln!(
            "{name}: rapid fire {:.3} ms a frame of muzzle work, peak {peak} particles",
            spent * 1e3 / 120.0
        );
        stage.renderer.set_viewmodel(None).unwrap();
    }
}

/// Enemies that hold a model in a slot of an external skeleton (T04-059): the soldiers' guns and helmets, seen from
/// the front and from the side. The pictures are kept for looking at; the placement itself is checked against the
/// data in `ss2-game/tests/attachment_slots.rs`.
#[test]
fn soldiers_hold_their_guns_in_their_hands() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let Some(mut stage) = Stage::new("1_1_jungle") else {
        return;
    };
    let eye = stage.session.camera().position;
    stage.run(1.0, eye);
    let (aim, _) = stage
        .open_heading(0.0, 14.0, 400.0)
        .expect("an open heading");
    let flat = Vec3::new(aim.x, 0.0, aim.z).normalize();
    let feet = stage.session.feet();
    let mut empty = Vec::new();
    for (i, name) in ["SciFi_Grunt", "SciFi_Gunner", "SciFi_Commander"]
        .iter()
        .enumerate()
    {
        let params = format!("Content/SeriousSam2/Databases/Puppets/Enemies/{name}.ep");
        let at = feet + flat * 8.0 + flat.cross(Vec3::Y) * (i as f32 - 1.0) * 3.0;
        let middle = at + Vec3::Y * 1.3;
        // The puppet faces -Z.
        let front = looking(middle + Vec3::new(1.2, 0.4, -3.6), middle);
        let side = looking(middle + Vec3::new(3.8, 0.4, -0.3), middle);
        empty.push(stage.picture(&front, &format!("held_{name}_nobody"), false));
        stage.puppet(910_000 + i as u32, &params, at, 100);
        let with = stage.picture(&front, &format!("held_{name}_front"), false);
        stage.picture(&side, &format!("held_{name}_side"), false);
        assert!(
            differing_pixels(&with, &empty[i]) > 500,
            "{name} is in the picture"
        );
    }
}

/// The bodies of projectiles in flight (T04-056): a rocket and a grenade the player fired, and enemies' shots put in
/// the air by hand, each seen from beside it.
#[test]
fn projectiles_fly_with_their_bodies() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let Some(mut stage) = Stage::new("1_1_jungle") else {
        return;
    };
    let eye = stage.session.camera().position;
    stage.run(1.0, eye);
    let eye = stage.session.camera().position;
    let (aim, _) = stage
        .open_heading(-0.05, 25.0, 400.0)
        .expect("an open heading");
    let side = aim.cross(Vec3::Y).normalize();
    stage.aim(aim);
    for (weapon, name, flight) in [(6, "rocket", 0.25), (7, "grenade", 0.3)] {
        stage.fire(weapon);
        stage.run(flight, eye);
        let view = stage
            .session
            .projectiles()
            .views()
            .next()
            .expect("in flight");
        eprintln!(
            "{name} at {} going {}, age {:.2}",
            view.position, view.velocity, view.age
        );
        let cam = looking(view.position + side * 1.6 + Vec3::Y * 0.35, view.position);
        let with = stage.picture(&cam, &format!("flight_{name}"), false);
        assert_eq!(stage.drawn, 1, "{name} has a body");
        stage.picture(&cam, &format!("flight_{name}_trail"), true);
        stage.run(6.0, eye);
        assert!(stage.session.projectiles().is_empty());
        let without = stage.picture(&cam, &format!("flight_{name}_gone"), false);
        assert_eq!(stage.drawn, 0);
        assert!(
            differing_pixels(&with, &without) > 150,
            "{name} is in the picture"
        );
    }

    let files = ss2_game::combat_fx_data::projectile_files(stage.game.vfs());
    for (i, name) in [
        "chainedball",
        "albinomagicball",
        "axe",
        "greenlaserbeam",
        "cannonball",
        "princchan_breath",
    ]
    .iter()
    .enumerate()
    {
        let file = format!("/{name}.ep");
        let path = files
            .iter()
            .find(|p| p.to_ascii_lowercase().ends_with(&file))
            .unwrap_or_else(|| panic!("no projectile {name}"));
        let at = eye + aim * 6.0;
        let view = ss2_game::combat_fx::ProjectileView {
            id: ss2_game::projectile::ProjectileId(900 + i as u64),
            source: ss2_game::combat_fx::ProjectileSource::of(path),
            position: at,
            velocity: side * 20.0,
            fire_power: 0.0,
            facing: side,
            age: 0.21,
            homing: false,
            turned: ss2_core::math::Quat::IDENTITY,
            touched_at: None,
        };
        let cam = looking(at - aim * 2.6 + Vec3::Y * 0.3, at);
        let empty = stage.picture(&cam, &format!("shot_{name}_gone"), true);
        stage.extra_views = vec![view];
        let with = stage.picture(&cam, &format!("shot_{name}"), true);
        stage.extra_views.clear();
        let pixels = differing_pixels(&with, &empty);
        eprintln!("{path}: {pixels} pixels");
        assert!(pixels > 60, "{name} is in the picture");
    }
}

/// T09-020: Kwongo, the first world's boss, is on the stage of his arena and drawn (data and GPU gated;
/// `SS2_FRAMES_OUT` keeps the picture).
#[test]
fn kwongo_is_drawn_in_his_arena() {
    use ss2_game::projectile::DamageTarget as _;
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let Some(mut stage) = Stage::new("1_8_bossarena") else {
        return;
    };
    let eye = stage.session.camera().position;
    stage.run(2.0, eye);
    let (boss, _) = stage.session.gameplay().boss().expect("the arena's boss");
    let puppet = stage.session.gameplay().puppet(boss).expect("the boss");
    let (at, aim) = (puppet.position, puppet.aim_point());
    eprintln!("boss at {at}, aim point {aim}");
    assert!(stage.draws.has_model(boss), "the boss has no model drawn");
    let from = stage.session.camera().position;
    let camera = looking(from, aim);
    let with = stage.picture(&camera, "kwongo", true);
    let away = looking(from, from + (from - aim));
    let without = stage.picture(&away, "kwongo_away", true);
    let seen = differing_pixels(&with, &without);
    eprintln!("{seen} pixels differ between the boss view and the view away");
    assert!(seen > 2_000, "the boss is not drawn");
}
