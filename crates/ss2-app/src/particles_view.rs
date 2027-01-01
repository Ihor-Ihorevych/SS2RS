//! The level's particle effects on screen (roadmap T04-013): the gameplay side keeps the state of its effect entities
//! (`ss2_game::entities::GameplayWorld::{particle_effects, effect_state, effect_emitting}`, the script commands `Start`,
//! `Stop`, `Terminate`, `EnableEmitting`, `DisableEmitting` and auto start) and queues the one-shot effects it starts
//! (`GameplayWorld::take_effect_events`: the spawners' spawn effects); this layer reads both every frame, with the
//! items lying in the world (their glows, `crate::item_particles`), turns them
//! into calls on the device-free particle system (`ss2_particles`), steps the system by the frame time and hands its
//! quads to the renderer's particle pass. Presentation only: nothing here writes back into the game state (taking the
//! queued events empties a queue kept for this layer alone).
//!
//! The effect files are read once at level load (one per distinct `.pfx`, the spawn effects' among them), their
//! textures once on first use (and again after a GPU device rebuild); nothing is read from disk during a frame for
//! the level's own effects. The effects of a fight (T04-054: [`crate::combat_particles`]) play through the same
//! system.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::crew::{KEPT, in_order};
use ss2_core::math::{Quat, Vec3};
use ss2_format_fx::pfx::Effect;
use ss2_format_mdl::DestructionConfig;
use ss2_format_tex::Texture;
use ss2_game::entities::{EffectState, GameplayWorld};
use ss2_game::shaker::ShakingParams;
use ss2_particles::effect::{LifeType, existence_time};
use ss2_particles::{Collider, EffectHandle, Owner, ParticleSystem, Placement, SystemConfig};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_render::{Renderer, TextureHandle};
use ss2_render_api::Camera;
use ss2_render_api::particles::{ParticleBatch, ParticleFrame};
use ss2_render_api::scene_data::{TexelFormat, TextureData};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::scene::{LevelScene, SkyViewer};

use crate::combat_particles::{CombatParticles, Fight, Play};
use crate::item_particles::ItemParticles;
use crate::load_ahead::{Prepared, key_of, memo};
use crate::power_up_look::{PowerUpEffects, Sparks};
use crate::projectile_render::GlowRun;
use crate::prop_particles::PropParticles;
use crate::puppet_effects::{ClipsOf, PuppetEffectsView, SlotPlace};
use crate::puppet_render::Playing;

/// Effect files read so far, by lower-case path (`None`: it could not be read).
pub(crate) type EffectFiles = BTreeMap<String, Option<Arc<Effect>>>;

/// One effect entity and what this layer last applied of its state.
struct EntityEffect {
    entity: EntityId,
    handle: EffectHandle,
    state: EffectState,
    emitting: bool,
    /// The script starts applied ([`GameplayWorld::effect_starts`]).
    starts: u32,
    /// Its serial in the level's file, by which its vis group is found.
    serial: Option<u32>,
    /// Seconds after its start that a one-shot effect is over; `None` for one that goes on.
    lasts: Option<f32>,
}

/// The particle effects of the level being played.
pub(crate) struct LevelParticles {
    system: ParticleSystem,
    entities: Vec<EntityEffect>,
    /// Every effect file read so far.
    files: EffectFiles,
    /// The effects of the fights.
    combat: CombatParticles,
    /// The player's breath in the cold (T09-318).
    breath: crate::cold_breath::ColdBreath,
    /// What the puppets' animations play at their slots.
    puppets: PuppetEffectsView,
    /// What the power-ups of the players play (T04-164).
    power_ups: PowerUpEffects,
    /// The glows of the items in the world.
    items: ItemParticles,
    /// What the props' own animations play (T09-924).
    props: PropParticles,
    /// Seeds the next one-shot effect's random numbers.
    next_seed: u64,
    /// Whether [`Self::sync`] ran: its first run finds the state a level or a saved game left.
    synced: bool,
    /// One per texture key of the system; `None` until loaded (or when it cannot be: drawn white).
    textures: Vec<Option<Option<TextureHandle>>>,
    /// The pictures read so far, by lower-case path (T03-046), the ones no effect has shown yet among them.
    pictures: BTreeMap<String, Option<TextureHandle>>,
    /// The renderer's world generation the textures belong to.
    textures_for: Option<u64>,
    frame: ParticleFrame<u32>,
    gpu: ParticleFrame<TextureHandle>,
    /// The blended parts of the projectiles' bodies this frame (T04-056), drawn after the particles.
    bodies: Vec<GlowRun>,
    /// The blob shadows this frame (T05-100), drawn before the particles so that nothing is darkened through them.
    shadows: Vec<GlowRun>,
    /// Where the level's sky is seen from ([`Self::see_sky`]), and what of this frame is drawn in it.
    sky: Option<SkyViewer>,
    sky_gpu: ParticleFrame<TextureHandle>,
    /// Seconds after which every effect entity's particles can be at their full count ([`Self::settle_time`]).
    settle: f32,
}

impl LevelParticles {
    /// Read the effect file of every effect entity of `gameplay` (each distinct file once) and make one stopped effect
    /// per entity; files that cannot be read are logged and skipped.
    pub(crate) fn load(gameplay: &GameplayWorld, vfs: &dyn Vfs) -> Self {
        Self::load_knowing(EffectFiles::new(), gameplay, vfs)
    }

    /// The effects of the same level for the state `gameplay` has come to since they were loaded (a saved game or a
    /// chapter was laid over it) or for another game in it (T02-049), with those of its fights. What was read is not
    /// read again: that took half a second of the frame a saved game appears in (T02-048). Nor are the pictures that
    /// are on the GPU, as long as the renderer's world is the one they are in ([`Self::keep_up`]).
    pub(crate) fn begun_anew(
        self,
        scene: &LevelScene,
        gameplay: &GameplayWorld,
        vfs: &dyn Vfs,
    ) -> Self {
        let mut anew = Self::load_knowing(self.files, gameplay, vfs);
        anew.combat = self.combat.begun_anew();
        anew.puppets = self.puppets.begun_anew();
        anew.pictures = self.pictures;
        anew.textures_for = self.textures_for;
        anew.load_fight(scene, gameplay, vfs);
        anew
    }

    /// [`Self::load`] with the effect files `files` read already.
    fn load_knowing(mut files: EffectFiles, gameplay: &GameplayWorld, vfs: &dyn Vfs) -> Self {
        let mut system = ParticleSystem::new(SystemConfig::default());
        system.set_bias(crate::level_session::particle_bias(vfs));
        let mut entities = Vec::new();
        let mut settle = 0.0f32;
        for path in gameplay.spawn_effect_particle_files() {
            load_file(&mut files, vfs, &path);
        }
        // T09-015h: and the beam gun's miss effect, which the weapon starts the same way.
        for path in ss2_game::beam_gun::effect_files(vfs) {
            load_file(&mut files, vfs, &path);
        }
        // T04-164: and the power-ups' of the players.
        for path in ss2_game::power_up_looks::effect_files(vfs) {
            load_file(&mut files, vfs, &path);
        }
        for setup in gameplay.particle_effects() {
            let effect = load_file(&mut files, vfs, &setup.effect);
            let Some(effect) = effect else { continue };
            settle = settle.max(settle_time(&effect));
            let lasts = (LifeType::from_raw(effect.life_type) == LifeType::Once)
                .then(|| existence_time(&effect));
            let handle = system.spawn(
                effect,
                owner_of(gameplay, setup.entity),
                setup.stretch,
                u64::from(setup.entity.index()),
                false,
                false,
            );
            entities.push(EntityEffect {
                entity: setup.entity,
                handle,
                state: EffectState::Idle,
                emitting: false,
                starts: 0,
                serial: setup.serial,
                lasts,
            });
        }
        // T09-273: and what the items, placed or yet to be made, glow with.
        let items = ItemParticles::load(gameplay.item_model_paths(), &mut files, vfs);
        let props = PropParticles::load(gameplay.prop_life_animations(), &mut files, vfs);
        tracing::info!(
            entities = entities.len(),
            files = files.len(),
            "particle effects loaded"
        );
        Self {
            system,
            entities,
            files,
            combat: CombatParticles::default(),
            breath: Default::default(),
            puppets: PuppetEffectsView::default(),
            power_ups: PowerUpEffects::default(),
            items,
            props,
            next_seed: 1 << 32,
            synced: false,
            textures: Vec::new(),
            pictures: BTreeMap::new(),
            textures_for: None,
            frame: ParticleFrame::default(),
            gpu: ParticleFrame::default(),
            bodies: Vec::new(),
            shadows: Vec::new(),
            sky: None,
            sky_gpu: ParticleFrame::default(),
            settle,
        }
    }

    /// Seconds after which an effect entity that emits from the start has its full count of particles: over the
    /// level's effect entities, the longest start delay plus particle life (T04-069). A level shot runs the effects
    /// this long, so a smoke column that took the player's first seconds to rise is as tall as when they look at it.
    pub(crate) fn settle_time(&self) -> f32 {
        self.settle
    }

    /// This frame's blob shadows (T05-100); they replace the last frame's.
    pub(crate) fn set_shadows(&mut self, shadows: Vec<GlowRun>) {
        self.shadows = shadows;
    }

    /// The blended triangles of this frame's projectile bodies; they replace the last frame's.
    pub(crate) fn set_bodies(&mut self, bodies: Vec<GlowRun>) {
        self.bodies = bodies;
    }

    /// Read what the fights of `scene`, whose enemies `gameplay` spawned, can need ([`CombatParticles::load`]).
    pub(crate) fn load_fight(
        &mut self,
        scene: &LevelScene,
        gameplay: &GameplayWorld,
        vfs: &dyn Vfs,
    ) {
        self.see_sky(scene, gameplay);
        let mut play = Play {
            system: &mut self.system,
            files: &mut self.files,
            vfs,
        };
        let puppets = gameplay
            .puppet_kinds()
            .into_iter()
            .map(|(params, _)| params);
        self.combat.load(scene, puppets, &mut play);
        // T03-109: the first breath in a cold level was read in the frame it was drawn.
        if !gameplay.freezing_zones().is_empty() {
            crate::cold_breath::prepare(&mut self.files, vfs);
        }
        self.prepare_puppets(gameplay, vfs);
    }

    /// Draw the effects that stand in the sky's own scene, the clouds of a level, with the sky (T04-186). Call it before
    /// the first step: seen from the level they are kilometres away.
    pub(crate) fn see_sky(&mut self, scene: &LevelScene, gameplay: &GameplayWorld) {
        self.sky = scene.sky_viewer;
        let Some(viewer) = self.sky else { return };
        for e in &mut self.entities {
            if viewer.sees(owner_of(gameplay, e.entity).placement.position) {
                self.system.set_in_sky(e.handle, viewer.position);
                // In none of the level's vis groups, wherever the camera is.
                e.serial = None;
            }
        }
    }

    /// Read what the animations of the level's puppets (T09-014) and static models (T09-905) play at their slots.
    pub(crate) fn prepare_puppets(&mut self, gameplay: &GameplayWorld, vfs: &dyn Vfs) {
        let kinds = gameplay.puppet_kinds();
        let mut kinds: Vec<String> = kinds.into_iter().map(|(params, _)| params).collect();
        let models = gameplay.animated_static_models().into_iter();
        kinds.extend(models.map(str::to_owned));
        self.puppets.prepare_all(kinds, &mut self.files, vfs);
    }

    /// The static models' part of what [`Self::follow_puppets`] is to follow (T09-905): the clips that play something.
    pub(crate) fn static_clips<'a>(&self, gameplay: &'a GameplayWorld) -> Vec<Playing<'a>> {
        crate::script_anim::static_playing(gameplay, |model| self.puppets.plays(model))
    }

    /// For a still of a level whose scripts have run (T09-905): two seconds of what the static models' clips start, as
    /// `draw` has posed them at `time`. Nothing is run when none starts anything.
    pub(crate) fn settle_static_clips(
        &mut self,
        gameplay: &mut GameplayWorld,
        scene: &LevelScene,
        draw: &crate::script_anim::ScriptDraw,
        time: f32,
        eye: Vec3,
        vfs: &dyn Vfs,
    ) {
        self.prepare_puppets(gameplay, vfs);
        if self.static_clips(gameplay).is_empty() {
            return;
        }
        for _ in 0..120 {
            let world = &*gameplay;
            let models = &scene.skinned_models;
            let place = |id, at: &crate::puppet_effects::SlotAt| {
                draw.slot_matrix(models, world, id, at, time)
            };
            let fade = crate::script_anim::STATIC_MODEL_FADE;
            let clips = |id| crate::script_anim::running(world, id, fade).collect();
            let playing = self.static_clips(world).into_iter();
            let _ = self.follow_puppets(playing, &place, &clips, eye, vfs);
            self.update(gameplay, 1.0 / 60.0, eye);
        }
    }

    /// Play the effects the drawn puppets' animations have reached ([`PuppetEffectsView::follow`]); call it before
    /// [`Self::update`], which steps them. Returns the camera shakes that start now.
    pub(crate) fn follow_puppets<'a>(
        &mut self,
        playing: impl Iterator<Item = Playing<'a>>,
        place: &SlotPlace<'_>,
        clips: &ClipsOf<'_>,
        eye: Vec3,
        vfs: &dyn Vfs,
    ) -> Vec<(Vec3, ShakingParams)> {
        let (system, files) = (&mut self.system, &mut self.files);
        self.puppets
            .follow(playing, place, clips, eye, system, files, vfs)
    }

    /// Play the effects of the power-ups the seen players have ([`PowerUpEffects::follow`]); before [`Self::update`] too.
    pub(crate) fn follow_power_ups(&mut self, wanted: &[Sparks<'_>], vfs: &dyn Vfs) {
        self.power_ups
            .follow(wanted, &mut self.system, &mut self.files, vfs);
    }

    /// Draw what the gameplay says of the fight this frame ([`CombatParticles::update`]); call it before
    /// [`Self::update`], which steps the effects.
    pub(crate) fn fight(&mut self, fight: Fight<'_>, vfs: &dyn Vfs) {
        let mut play = Play {
            system: &mut self.system,
            files: &mut self.files,
            vfs,
        };
        self.combat.update(fight, &mut play);
    }

    /// [`CombatParticles::projectile_breaks`].
    pub(crate) fn projectile_breaks(
        &self,
        events: &[ss2_game::combat_fx::CombatFx],
        velocity: &dyn Fn(ss2_game::projectile::ProjectileId) -> ss2_core::math::Vec3,
    ) -> Vec<ss2_game::debris::ModelBreak> {
        self.combat.projectile_breaks(events, velocity)
    }

    /// `dt` seconds of the breath of the player whose eyes are `eyes`, frozen to `ratio` (T09-318); how loud the shiver
    /// is when one is due.
    pub(crate) fn cold_breath(
        &mut self,
        ratio: f32,
        eyes: &Camera,
        dt: f32,
        vfs: &dyn Vfs,
    ) -> Option<f32> {
        let owner = Owner {
            placement: Placement {
                position: eyes.position,
                rotation: eyes.rotation,
            },
            ..Owner::default()
        };
        let (system, files) = (&mut self.system, &mut self.files);
        self.breath.step(ratio, owner, dt, system, files, vfs)
    }

    /// The effects behind the flying pieces of debris ([`CombatParticles::debris_trails`]).
    pub(crate) fn debris_trails(&mut self, pieces: &[ss2_game::debris::Piece], vfs: &dyn Vfs) {
        let mut play = Play {
            system: &mut self.system,
            files: &mut self.files,
            vfs,
        };
        self.combat.debris_trails(pieces, &mut play);
    }

    /// The effects of the fights.
    #[cfg(test)]
    pub(crate) fn combat(&self) -> &CombatParticles {
        &self.combat
    }

    /// Start the one-shot effects the game queued, apply the effect entities' state changes since the last frame, move
    /// them with their entities and step every effect by `dt` seconds for a camera at `camera`.
    pub(crate) fn update(&mut self, gameplay: &mut GameplayWorld, dt: f32, camera: Vec3) {
        self.sync(gameplay);
        self.system.update(dt, camera);
    }

    /// [`Self::update`] in two parts: this one starts the game's effects and follows its entities; [`Self::step`] steps
    /// every effect. The split lets the step borrow the level's collision world, which the game's own state shares.
    pub(crate) fn sync(&mut self, gameplay: &mut GameplayWorld) {
        for event in gameplay.take_effect_events() {
            let Some(Some(effect)) = self.files.get(&event.effect.to_ascii_lowercase()) else {
                continue;
            };
            let owner = Owner {
                placement: Placement {
                    position: event.position,
                    rotation: event.rotation,
                },
                ..Owner::default()
            };
            self.system.spawn(
                effect.clone(),
                owner,
                event.stretch,
                self.next_seed,
                true,
                true,
            );
            self.next_seed += 1;
        }
        let gameplay = &*gameplay;
        for e in &mut self.entities {
            let state = gameplay.effect_state(e.entity).unwrap_or_default();
            let emitting = gameplay.effect_emitting(e.entity).unwrap_or(false);
            let starts = gameplay.effect_starts(e.entity);
            // A one-shot that was over before this view was made (a saved game's) stays over: taken as applied,
            // so that only another `Start` plays it. So does one that was started before a co-op guest came (T08-159).
            if taken_as_over(self.synced, e.lasts, state, gameplay.effect_age(e.entity)) {
                (e.state, e.starts, e.emitting) = (state, starts, emitting);
            }
            if begins_anew((e.state, e.starts), (state, starts)) {
                match state {
                    EffectState::Started => self.system.start(e.handle),
                    EffectState::Stopped | EffectState::Idle => self.system.stop(e.handle),
                    // Dies out: no new particles; the entity is not deleted (only code-spawned effects are).
                    EffectState::Terminating => self.system.set_emitting(e.handle, false),
                }
                if state == EffectState::Started {
                    // The system's start emits.
                    e.emitting = true;
                }
                e.state = state;
                e.starts = starts;
            }
            if emitting != e.emitting {
                self.system.set_emitting(e.handle, emitting);
                e.emitting = emitting;
            }
            self.system
                .set_owner(e.handle, owner_of(gameplay, e.entity));
        }
        self.synced = true;
        self.items.sync(gameplay, &mut self.system);
        self.props.sync(gameplay, &mut self.system);
    }

    /// Step every effect by `dt` seconds for a camera at `camera`; the particles of the effects that ask for it
    /// (T04-055) bounce on the level's static geometry in `world`.
    pub(crate) fn step(&mut self, dt: f32, camera: Vec3, world: Option<&dyn SpatialQuery>) {
        let rays = world.map(WorldRays);
        self.system
            .update_in(dt, camera, rays.as_ref().map(|r| r as &dyn Collider));
    }

    /// The particle density option: the share of particles made, 0.1 to 1 (1 is as authored).
    pub(crate) fn set_density(&mut self, density: f32) {
        self.system.set_density(density);
    }

    /// The pictures of every effect read so far that are not on the GPU yet, for [`Self::load_picture`]: a
    /// level has some 70, up to 2 ms each on a PC, which the frame an effect first shows would wait for (T03-046).
    pub(crate) fn missing_pictures(&mut self, renderer: &Renderer) -> BTreeSet<String> {
        self.keep_up(renderer);
        let mut paths = picture_paths(&self.files, &self.items);
        paths.retain(|path| !self.pictures.contains_key(path));
        paths
    }

    /// Read what a hit on the model at `model`, which is of `material`, looks like (T03-109).
    pub(crate) fn prepare_surface(&mut self, vfs: &dyn Vfs, model: &str, material: Option<String>) {
        self.combat
            .prepare_surface(vfs, model, material, &mut self.files);
    }

    /// Read and upload the picture at `path` now.
    pub(crate) fn load_picture(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs, path: &str) {
        self.keep_up(renderer);
        picture(&mut self.pictures, renderer, Some(vfs), path);
    }

    /// Read the effects the model at `model` plays as it breaks, by its destruction configuration.
    pub(crate) fn prepare_break(
        &mut self,
        vfs: &dyn Vfs,
        model: &str,
        config: Option<&DestructionConfig>,
    ) {
        self.combat
            .prepare_break(vfs, model, config, &mut self.files);
    }

    /// Forget the uploads of a renderer world that is gone.
    fn keep_up(&mut self, renderer: &Renderer) {
        let generation = renderer.world_generation();
        if self.textures_for != Some(generation) {
            self.textures.clear();
            self.pictures.clear();
            self.textures_for = Some(generation);
        }
    }

    /// How many particles are alive.
    pub(crate) fn live_particles(&self) -> usize {
        self.system.live_particles()
    }

    /// Hand this frame's particles, as `camera` sees them, to `renderer` (loading the textures they need the first
    /// time).
    ///
    /// `item_groups` is the vis box of each item that is in one ([`crate::item_render::ItemDraws::groups`]): the glow
    /// of an item past its box's distance is left out like the item.
    pub(crate) fn draw(
        &mut self,
        renderer: &mut Renderer,
        vfs: Option<&dyn Vfs>,
        camera: &Camera,
        item_groups: &BTreeMap<EntityId, usize>,
    ) {
        self.keep_up(renderer);
        let hidden = renderer.hidden_vis_effects(camera);
        for e in &self.entities {
            let off = e.serial.is_some_and(|s| hidden.contains(&s));
            self.system.set_hidden(e.handle, off);
        }
        if !item_groups.is_empty() {
            let mut drawn = Vec::new();
            renderer.vis_groups_drawn(camera, &mut drawn);
            self.items.hide(&mut self.system, item_groups, &drawn);
        }
        self.textures.resize(self.system.textures().len(), None);
        if let Some(viewer) = self.sky {
            let there = Camera {
                position: viewer.position,
                ..*camera
            };
            self.system.build_sky_frame(&there, &mut self.frame);
            self.sky_gpu.clear();
            self.sky_gpu
                .vertices
                .extend_from_slice(&self.frame.vertices);
            for b in &self.frame.batches {
                let texture = b.texture.and_then(|k| {
                    *self.textures[k as usize].get_or_insert_with(|| {
                        let path = &self.system.textures()[k as usize];
                        picture(&mut self.pictures, renderer, vfs, path)
                    })
                });
                self.sky_gpu.batches.push(ParticleBatch {
                    tiled: false,
                    texture,
                    blend: b.blend,
                    vertices: b.vertices.clone(),
                });
            }
            if let Err(e) = renderer.set_sky_particles(&self.sky_gpu, viewer.position) {
                tracing::warn!(error = %e, "the sky's particles not drawn");
                self.textures_for = None;
            }
        }
        self.system.build_frame(camera, &mut self.frame);
        self.gpu.clear();
        for run in &self.shadows {
            let start = self.gpu.vertices.len() as u32;
            self.gpu.vertices.extend_from_slice(&run.vertices);
            self.gpu.batches.push(ParticleBatch {
                tiled: run.tiled,
                texture: run.texture,
                blend: run.blend,
                vertices: start..self.gpu.vertices.len() as u32,
            });
        }
        let base = self.gpu.vertices.len() as u32;
        self.gpu.vertices.extend_from_slice(&self.frame.vertices);
        for b in &self.frame.batches {
            let texture = b.texture.and_then(|k| {
                let slot = &mut self.textures[k as usize];
                *slot.get_or_insert_with(|| {
                    let path = &self.system.textures()[k as usize];
                    picture(&mut self.pictures, renderer, vfs, path)
                })
            });
            self.gpu.batches.push(ParticleBatch {
                tiled: false,
                texture,
                blend: b.blend,
                vertices: b.vertices.start + base..b.vertices.end + base,
            });
        }
        for run in &self.bodies {
            let start = self.gpu.vertices.len() as u32;
            self.gpu.vertices.extend_from_slice(&run.vertices);
            self.gpu.batches.push(ParticleBatch {
                tiled: run.tiled,
                texture: run.texture,
                blend: run.blend,
                vertices: start..self.gpu.vertices.len() as u32,
            });
        }
        if let Err(e) = renderer.set_particles(&self.gpu) {
            tracing::warn!(error = %e, "particles not drawn");
            self.textures_for = None;
        }
    }
}

/// Whether an effect entity's state is to be applied again: it changed, or a script started the running
/// effect once more (`Start` always runs the started state, which plays the effect from its beginning).
fn begins_anew(applied: (EffectState, u32), now: (EffectState, u32)) -> bool {
    applied.0 != now.0 || (now.0 == EffectState::Started && applied.1 != now.1)
}

/// Whether an effect in `state`, started `age` seconds ago, has played out: a one-shot that `lasts` no longer
/// than that. Loops never have, nor has one whose start is not known.
fn is_over(lasts: Option<f32>, state: EffectState, age: Option<f32>) -> bool {
    state == EffectState::Started && lasts.zip(age).is_some_and(|(lasts, age)| age >= lasts)
}

/// Whether an effect [`is_over`] without having been shown: at the first look of a view, and at any look for one that was started before a
/// co-op guest came (its age is infinite), whose view has drawn a while when the host first tells of it.
fn taken_as_over(synced: bool, lasts: Option<f32>, state: EffectState, age: Option<f32>) -> bool {
    (!synced || age == Some(f32::INFINITY)) && is_over(lasts, state, age)
}

/// The level's static geometry as the particles' ray target (the engine casts one ray per particle per frame).
struct WorldRays<'a>(&'a dyn SpatialQuery);

impl Collider for WorldRays<'_> {
    fn hit(&self, from: Vec3, direction: Vec3, max: f32) -> Option<f32> {
        let ray = Ray::new(from, direction)?;
        let filter = QueryFilter {
            dynamics: false,
            ..QueryFilter::default()
        };
        self.0.raycast(&ray, max, &filter).map(|hit| hit.distance)
    }
}

/// Where entity `id` is this frame (its world transform: a parented effect follows its parent).
fn owner_of(gameplay: &GameplayWorld, id: EntityId) -> Owner {
    let Ok(t) = gameplay.model().world_transform(id) else {
        return Owner::default();
    };
    let rotation = Quat::from_array(t.rotation);
    Owner {
        placement: Placement {
            position: Vec3::from(t.translation),
            rotation: if rotation.is_finite() && rotation.length_squared() > 0.0 {
                rotation.normalize()
            } else {
                Quat::IDENTITY
            },
        },
        ..Owner::default()
    }
}

/// The name a picture is set aside under by a plan, with its path.
const PICTURE: &str = "picture";

/// Read the picture at `path` for the [`picture`] of a step to come.
pub(crate) fn plan_picture(vfs: &dyn Vfs, path: &str, out: &mut Prepared) {
    out.put(PICTURE, &key_of(path), read_texture(vfs, path));
}

/// The picture at `path` on the GPU, read the first time (a failure is logged once: drawn white).
pub(crate) fn picture(
    pictures: &mut BTreeMap<String, Option<TextureHandle>>,
    renderer: &mut Renderer,
    vfs: Option<&dyn Vfs>,
    path: &str,
) -> Option<TextureHandle> {
    *pictures
        .entry(path.to_ascii_lowercase())
        .or_insert_with(|| {
            vfs.ok_or_else(|| "no game data".to_string())
                .and_then(|vfs| memo(PICTURE, &key_of(path), || read_texture(vfs, path)))
                .and_then(|data| renderer.create_texture_whole(&data).map_err(|e| e.to_string()))
                .inspect_err(|e| {
                    tracing::warn!(texture = %path, error = %e, "particle texture not loaded (drawn white)");
                })
                .ok()
        })
}

/// The effect at `path`, read the first time it is asked for (a failure is logged once and remembered).
pub(crate) fn load_file(files: &mut EffectFiles, vfs: &dyn Vfs, path: &str) -> Option<Arc<Effect>> {
    files
        .entry(path.to_ascii_lowercase())
        .or_insert_with(|| kept_effect(path, read_effect(vfs, path)))
        .clone()
}

/// [`load_file`] for every one of `paths`, on the threads of the load if it is one (T02-048).
pub(crate) fn load_files(files: &mut EffectFiles, vfs: &dyn Vfs, paths: &BTreeSet<String>) {
    let mut seen = BTreeSet::new();
    let unread: Vec<&String> = paths
        .iter()
        .filter(|path| {
            let key = path.to_ascii_lowercase();
            !files.contains_key(&key) && seen.insert(key)
        })
        .collect();
    let read = |path: &&String| read_effect(vfs, path);
    in_order(&unread, KEPT, read, |path, effect| {
        files.insert(path.to_ascii_lowercase(), kept_effect(path, effect));
    });
}

/// What is kept of the effect file `path`: an unreadable one is told of once.
fn kept_effect(path: &str, read: Result<Effect, String>) -> Option<Arc<Effect>> {
    read.map(Arc::new)
        .map_err(|e| tracing::warn!(effect = %path, error = %e, "particle effect not loaded"))
        .ok()
}

fn read_effect(vfs: &dyn Vfs, path: &str) -> Result<Effect, String> {
    let vpath = VfsPath::new(path).map_err(|e| e.to_string())?;
    let bytes = vfs.read(&vpath).map_err(|e| e.to_string())?;
    Effect::from_bytes(&bytes).map_err(|e| e.to_string())
}

/// A particle texture as RGBA8 (the first mip level).
pub(crate) fn read_texture(vfs: &dyn Vfs, path: &str) -> Result<TextureData, String> {
    let vpath = VfsPath::new(path).map_err(|e| e.to_string())?;
    let bytes = vfs.read(&vpath).map_err(|e| e.to_string())?;
    let tex = Texture::from_bytes(&bytes).map_err(|e| e.to_string())?;
    let rgba = tex.decode_level(0).map_err(|e| e.to_string())?;
    Ok(TextureData {
        width: rgba.width,
        height: rgba.height,
        format: TexelFormat::Rgba8,
        mips: vec![rgba.pixels],
        repeat_u: false,
        repeat_v: false,
        border: false,
        cube: false,
    })
}

/// The longest start delay plus particle life over the particle effects of `effect` ([`LevelParticles::settle_time`]).
fn settle_time(effect: &Effect) -> f32 {
    effect
        .particle_effects
        .iter()
        .map(|p| p.member_8.max(0.0) + ss2_particles::effect::particle_max_life(p))
        .filter(|t| t.is_finite())
        .fold(0.0, f32::max)
}

#[cfg(test)]
impl LevelParticles {
    /// The effect files that were read.
    pub(crate) const fn files(&self) -> &EffectFiles {
        &self.files
    }

    /// Everything that was read for the level, with the effect `files` or without, written out, to be compared
    /// (T02-048).
    pub(crate) fn fingerprint(
        &self,
        files: bool,
        out: &mut dyn std::fmt::Write,
    ) -> std::fmt::Result {
        for e in &self.entities {
            write!(out, "{:?}", (e.entity, e.handle, e.serial, e.lasts))?;
        }
        if files {
            write!(out, "{:?}", self.files)?;
        }
        self.combat.fingerprint(out)?;
        self.puppets.fingerprint(out)?;
        self.items.fingerprint(out)
    }
}

/// The pictures of the effects in `files` and of those that an item's model keeps in itself (T03-109: the glow of the
/// helicopter's rockets is in no file of its own, and its picture was read in the frame it first showed).
pub(crate) fn picture_paths(files: &EffectFiles, items: &ItemParticles) -> BTreeSet<String> {
    files
        .values()
        .flatten()
        .chain(items.effects())
        .flat_map(|effect| &effect.particle_effects)
        .flat_map(|p| {
            let shafts = ss2_particles::system::shafts_of(p);
            [Some(&p.texture), shafts.map(|c| &c.texture)]
        })
        .filter_map(|t| t?.texture.as_deref())
        .map(str::to_ascii_lowercase)
        .collect()
}

#[cfg(test)]
#[path = "particles_view_tests.rs"]
mod tests;
