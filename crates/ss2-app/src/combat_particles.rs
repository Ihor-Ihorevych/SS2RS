//! The effects of a fight on screen (roadmap T04-054): projectile trails and explosions, what a pellet's hit throws up
//! (the surface's material, blood on a puppet), the burst of a puppet that explodes as it dies, the flames on a
//! burning one, and the player's water (T07-063): the splash of a wading step (the shallow-water material's `Step`)
//! and a diver's bubbles (`UnderWaterBubbles` of the player model), and (T07-064) the splash of a prop that goes into
//! water (`propsplash.pfx`). The gameplay notes what happened
//! (`ss2_game::combat_fx`), the data says what it looks like (`ss2_game::combat_fx_data`, which also says where each
//! rule comes from) and this module turns both into effects of the level's particle system ([`crate::particles_view::LevelParticles`], which owns the system and the effect
//! files). **Presentation only**: nothing here reaches back into the game.
//!
//! Everything is read when the level loads: the projectile files, the level's surface materials, the flames, every
//! kind of puppet the level can ever have (its surface and its exploding death) and all their effect files. A kind
//! that was not foreseen is read the first time it is needed.
//!
//! **Chosen here** (not the original's): which alternative of a weighted effect plays (a counter, not the engine's
//! random numbers); an effect on a hit surface is turned to look along the surface normal; at most
//! [`MAX_ONE_SHOTS`] one-shot effects and [`MAX_TRAILS`] trails at once (the oldest, or the new trail, is dropped)
//! under the particle system's own hard budget.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use ss2_core::crew::{KEPT, in_order};
use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_fx::pfx::Effect;
use ss2_format_mdl::{DestructionConfig, DestructionParticles};
use ss2_game::combat_fx::{
    BurningPuppet, CombatFx, DeathBurst, PROP_LAND_EVENT, ProjectileBurst, ProjectileSource,
    ProjectileView, Surface, SurfaceImpact,
};
use ss2_game::combat_fx_data::{
    self, BULLET_HIT_EVENT, CORPSE_DISAPPEAR, FlameLook, ProjectileVisual, PuppetEffects,
    SurfaceEffects, Weighted,
};
use ss2_game::debris::{ModelBreak, Rolls, destruction_of, spread_places};
use ss2_game::projectile::ProjectileId;
use ss2_game::world_sounds::SHALLOW_WATER_MATERIAL;
use ss2_particles::sim::look_along;
use ss2_particles::{EffectHandle, Owner, ParticleSystem, Placement};
use ss2_physics::query::PhysMaterialId;
use ss2_render_api::skinning::SkeletonData;
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::scene::LevelScene;

use ss2_game::debris::Piece;

use crate::particles_view::{EffectFiles, load_file, load_files};
use crate::player_sound::PLAYER_MODEL;

/// The most one-shot effects of a fight at once.
pub(crate) const MAX_ONE_SHOTS: usize = 192;
/// The most projectile trails at once.
pub(crate) const MAX_TRAILS: usize = 128;
/// The most pieces of debris trailing an effect at once.
const MAX_PIECE_TRAILS: usize = 48;
/// The most flames drawn at once, over every burning puppet.
pub(crate) const MAX_FLAME_EFFECTS: usize = 64;
/// The `Step` event of a material's scheme: what a foot on the ground plays (T04-110), and what a wading step plays of
/// the shallow-water material.
const STEP_EVENT: &str = "Step";
/// The splash a prop throws up as it goes into water (T07-064): `en_pfxSplash`, the same file in all 1,726 placed props
/// of the 59 worlds.
const PROP_SPLASH: &str = "Content/SeriousSam2/Effects/Props/PropSplash.pfx";
/// The event of the player model's particle scheme a diver's bubbles play.
const BUBBLES_EVENT: &str = "UnderWaterBubbles";

/// What the gameplay says of the fight this frame.
pub(crate) struct Fight<'a> {
    /// What happened since the last frame (`PlaySession::take_combat_fx`).
    pub(crate) events: Vec<CombatFx>,
    /// Every live projectile.
    pub(crate) projectiles: Vec<ProjectileView>,
    /// Every burning puppet.
    pub(crate) burning: Vec<BurningPuppet>,
    /// The world positions of a puppet's bones as it is drawn (empty: no model).
    pub(crate) bones: &'a dyn Fn(&BurningPuppet) -> Vec<Vec3>,
}

/// One flame on a burning puppet.
struct Flame {
    handle: EffectHandle,
    /// The bone it sits on, an index into [`Fight::bones`]' answer.
    bone: Option<usize>,
}

/// The effects of the fights of the level being played.
#[derive(Default)]
pub(crate) struct CombatParticles {
    projectiles: BTreeMap<ProjectileSource, ProjectileVisual>,
    /// The level's physical materials (`ss2_world::collision::physical_materials`).
    materials: Vec<String>,
    /// What each material plays, by lower-case path (`None`: unreadable).
    surfaces: BTreeMap<String, Option<SurfaceEffects>>,
    /// Each puppet kind by parameter file (`None`: unreadable).
    puppets: BTreeMap<String, Option<PuppetEffects>>,
    /// The material of each prop, door or mover-part model, by lower-case path (T07-009).
    model_materials: BTreeMap<String, Option<String>>,
    /// The particle effects of the models that broke (T09-160), by path.
    broken: BTreeMap<String, Vec<DestructionParticles>>,
    /// Where the effects of a spread break are placed.
    places: Rolls,
    flame: Option<FlameLook>,
    /// The player's bubbles under water (empty: none read).
    bubbles: Vec<Weighted>,
    trails: BTreeMap<ProjectileId, EffectHandle>,
    /// The trail of each flying piece of debris, by the piece's number.
    pieces: BTreeMap<u64, EffectHandle>,
    flames: BTreeMap<EntityId, Vec<Flame>>,
    /// Where the latest flame took hold of each puppet.
    ignitions: BTreeMap<EntityId, Vec3>,
    /// Effects that remove themselves once done, oldest first.
    one_shots: VecDeque<EffectHandle>,
    /// Counts the random choices.
    rolls: u64,
}

/// The effect system and the files this module plays through.
pub(crate) struct Play<'a> {
    pub(crate) system: &'a mut ParticleSystem,
    pub(crate) files: &'a mut EffectFiles,
    pub(crate) vfs: &'a dyn Vfs,
}

/// A well-mixed number for choice `n` (SplitMix64).
fn mix(n: u64) -> u64 {
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn owner_at(position: Vec3, rotation: Quat) -> Owner {
    Owner {
        placement: Placement { position, rotation },
        ..Owner::default()
    }
}

/// The owner of an effect on a surface met at `point` with `normal` by something flying along `direction`.
fn surface_owner(point: Vec3, rotation: Quat, normal: Vec3, direction: Vec3) -> Owner {
    // The engine's collision triangles are two-sided: the normal that faces the shot.
    let normal = if normal.dot(direction) > 0.0 {
        -normal
    } else {
        normal
    };
    let reflected = direction - 2.0 * direction.dot(normal) * normal;
    Owner {
        direction: normal.try_normalize(),
        reflected: reflected.try_normalize(),
        ..owner_at(point, rotation)
    }
}

impl CombatParticles {
    /// Read what the fights of `scene` can need: every projectile's trail and explosion, the level's materials, the
    /// kinds of puppet `puppets` names (parameter files), the flames and all their effect files.
    pub(crate) fn load(
        &mut self,
        scene: &LevelScene,
        puppets: impl IntoIterator<Item = String>,
        play: &mut Play<'_>,
    ) {
        let vfs = play.vfs;
        let mut files = BTreeSet::new();
        let mut unresolved = 0usize;
        let paths = combat_fx_data::projectile_files(vfs);
        let paths: Vec<_> = paths
            .into_iter()
            .filter(|path| !self.projectiles.contains_key(&ProjectileSource::of(path)))
            .collect();
        let read = |path: &String| combat_fx_data::projectile_visual(vfs, path);
        in_order(&paths, KEPT, read, |path, visual| match visual {
            Ok(visual) => {
                files.extend(
                    visual
                        .trail
                        .iter()
                        .chain(&visual.explosion)
                        .map(|w| w.effect.clone()),
                );
                self.projectiles.insert(ProjectileSource::of(path), visual);
            }
            Err(e) => {
                unresolved += 1;
                tracing::debug!(error = %e, "projectile effects not read");
            }
        });
        self.materials = ss2_world::collision::physical_materials(scene);
        for path in self.materials.clone() {
            if let Some(surface) = self.surface(vfs, &path) {
                files.extend(surface.files().map(str::to_string));
            }
        }
        let puppets: Vec<String> = puppets.into_iter().collect();
        self.read_puppets(&puppets, vfs);
        for params in &puppets {
            let Some(effects) = self.puppet(params, vfs) else {
                continue;
            };
            let surface = effects.surface.clone();
            files.extend(effects.trails.iter().cloned());
            files.extend(
                effects
                    .bubbles
                    .iter()
                    .chain(&effects.drown)
                    .map(|w| w.effect.clone()),
            );
            files.extend(
                effects
                    .death
                    .iter()
                    .flat_map(|d| &d.alternatives)
                    .map(|w| w.effect.clone()),
            );
            if let Some(surface) = surface.and_then(|m| self.surface(vfs, &m)) {
                files.extend(surface.files().map(str::to_string));
            }
        }
        match combat_fx_data::flame_look(vfs) {
            Ok(look) => {
                files.insert(look.effect.clone());
                files.extend(look.model_effect.clone());
                self.flame = Some(look);
            }
            Err(e) => tracing::warn!(error = %e, "flames not drawn"),
        }
        if let Some(water) = self.surface(vfs, SHALLOW_WATER_MATERIAL) {
            files.extend(water.files().map(str::to_string));
        }
        files.insert(PROP_SPLASH.to_string());
        files.insert(CORPSE_DISAPPEAR.to_string());
        match player_bubbles(vfs) {
            Ok(bubbles) => {
                files.extend(bubbles.iter().map(|w| w.effect.clone()));
                self.bubbles = bubbles;
            }
            Err(e) => tracing::warn!(error = %e, "bubbles not drawn"),
        }
        load_files(play.files, vfs, &files);
        tracing::info!(
            projectiles = self.projectiles.len(),
            unresolved,
            materials = self.materials.len(),
            puppet_kinds = self.puppets.len(),
            files = files.len(),
            "combat effects loaded"
        );
    }

    /// Draw what `fight` says: new effects for its events, the trails and the flames moved with their owners.
    pub(crate) fn update(&mut self, fight: Fight<'_>, play: &mut Play<'_>) {
        self.one_shots
            .retain(|h| play.system.instance(*h).is_some());
        // The trails first: a projectile that burst takes its trail to the place of the burst.
        let live: BTreeMap<ProjectileId, ProjectileView> =
            fight.projectiles.iter().map(|v| (v.id, *v)).collect();
        for event in &fight.events {
            if let CombatFx::Burst(burst) = event {
                self.end_trail(burst, play);
            }
        }
        let gone: Vec<ProjectileId> = self
            .trails
            .keys()
            .copied()
            .filter(|id| !live.contains_key(id))
            .collect();
        for id in gone {
            if let Some(handle) = self.trails.remove(&id) {
                self.let_die(handle, play.system);
            }
        }
        for view in live.values() {
            self.follow(view, play);
        }
        for event in fight.events {
            match event {
                CombatFx::Burst(burst) => self.burst(&burst, play),
                CombatFx::Impact(impact) => self.impact(&impact, play),
                CombatFx::Touch { event, impact } => self.surface_effect(
                    &impact.surface,
                    event,
                    impact.point,
                    impact.normal,
                    impact.direction,
                    1.0,
                    play,
                ),
                CombatFx::PropLand(land) => self.surface_effect(
                    &land.surface,
                    PROP_LAND_EVENT,
                    land.point,
                    land.normal,
                    -land.normal,
                    land.stretch,
                    play,
                ),
                CombatFx::Death(death) => self.death(&death, play),
                CombatFx::Broke(broke) => self.broke(&broke, play),
                CombatFx::CorpseSink(sink) => {
                    let owner = owner_at(sink.position, Quat::IDENTITY);
                    self.one_shot(CORPSE_DISAPPEAR, owner, sink.size, play);
                }
                CombatFx::Step { impact, stretch } => self.surface_effect(
                    &impact.surface,
                    STEP_EVENT,
                    impact.point,
                    impact.normal,
                    impact.direction,
                    stretch,
                    play,
                ),
                CombatFx::Wade { point, stretch } => self.material_effect(
                    SHALLOW_WATER_MATERIAL,
                    STEP_EVENT,
                    point,
                    Vec3::Y,
                    Vec3::NEG_Y,
                    stretch,
                    play,
                ),
                // As the original places it: at the point, not turned (the fluid's own rotation).
                CombatFx::PropSplash { point, stretch } => {
                    self.one_shot(PROP_SPLASH, owner_at(point, Quat::IDENTITY), stretch, play);
                }
                CombatFx::Bubbles { position, rotation } => {
                    let alternatives = self.bubbles.clone();
                    if let Some((path, scale)) = self.choose(&alternatives) {
                        self.one_shot(&path, owner_at(position, rotation), scale, play);
                    }
                }
                // T09-410: a puppet's, from its own model's scheme.
                CombatFx::PuppetWater(water) => {
                    let alternatives = self
                        .puppet(&water.params_path, play.vfs)
                        .map(|e| if water.drown { &e.drown } else { &e.bubbles }.clone());
                    if let Some((path, scale)) = alternatives.and_then(|a| self.choose(&a)) {
                        self.one_shot(&path, owner_at(water.position, water.rotation), scale, play);
                    }
                }
                CombatFx::Ignite { entity, point } => {
                    self.ignitions.insert(entity, point);
                }
                // T09-328: the flame of a model, at the touch, as the original places it.
                CombatFx::ModelFlame { point } => {
                    let path = self.flame.as_ref().and_then(|f| f.model_effect.clone());
                    if let Some(path) = path {
                        self.one_shot(&path, owner_at(point, Quat::IDENTITY), 1.0, play);
                    }
                }
                // A flung tool is a piece of debris (`crate::debris_view`).
                CombatFx::ToolFlew(_) | CombatFx::Trail(_) => {}
            }
        }
        self.burn(&fight.burning, fight.bones, play);
    }

    /// How many trails follow a projectile.
    #[cfg(test)]
    pub(crate) fn live_trails(&self) -> usize {
        self.trails.len()
    }

    /// How many flames are drawn.
    #[cfg(test)]
    pub(crate) fn live_flames(&self) -> usize {
        self.flames.values().map(Vec::len).sum()
    }

    /// The models that break as the projectiles among `events` burst: the original's `OnExplode` also
    /// plays the destruction configuration of the projectile's model (the comets', rocks' and
    /// snowball's pieces, sounds and camera shake), which most models do not have.
    pub(crate) fn projectile_breaks(
        &self,
        events: &[CombatFx],
        velocity: &dyn Fn(ProjectileId) -> Vec3,
    ) -> Vec<ModelBreak> {
        events
            .iter()
            .filter_map(|event| {
                let CombatFx::Burst(burst) = event else {
                    return None;
                };
                let visual = self.projectiles.get(&burst.source)?;
                let mut broke = ModelBreak::new(
                    visual.model.clone(),
                    burst.position,
                    look_along(burst.direction),
                    visual.stretch_at(burst.fire_power),
                );
                // T09-829: its pieces fly on as it flew.
                broke.velocity = velocity(burst.id);
                Some(broke)
            })
            .collect()
    }

    /// How many one-shot (or dying) effects are tracked.
    #[cfg(test)]
    pub(crate) fn one_shot_count(&self) -> usize {
        self.one_shots.len()
    }

    /// Give a level its projectile visuals and materials by hand.
    #[cfg(test)]
    pub(crate) fn with(
        projectiles: Vec<(ProjectileSource, ProjectileVisual)>,
        materials: Vec<(String, SurfaceEffects)>,
        flame: Option<FlameLook>,
    ) -> Self {
        Self {
            projectiles: projectiles.into_iter().collect(),
            materials: materials.iter().map(|(p, _)| p.clone()).collect(),
            surfaces: materials
                .into_iter()
                .map(|(p, s)| (p.to_ascii_lowercase(), Some(s)))
                .collect(),
            flame,
            ..Self::default()
        }
    }

    /// Give a puppet kind its effects by hand.
    #[cfg(test)]
    pub(crate) fn add_puppet(&mut self, params_path: &str, effects: PuppetEffects) {
        self.puppets.insert(params_path.to_string(), Some(effects));
    }

    fn roll(&mut self) -> u64 {
        self.rolls += 1;
        mix(self.rolls)
    }

    fn choose(&mut self, alternatives: &[Weighted]) -> Option<(String, f32)> {
        let roll = self.roll();
        combat_fx_data::pick(alternatives, roll).map(|w| (w.effect.clone(), w.scale))
    }

    fn effect(play: &mut Play<'_>, path: &str) -> Option<Arc<Effect>> {
        load_file(play.files, play.vfs, path)
    }

    /// Start the one-shot effect at `path`.
    fn one_shot(&mut self, path: &str, owner: Owner, stretch: f32, play: &mut Play<'_>) {
        let Some(effect) = Self::effect(play, path) else {
            return;
        };
        while self.one_shots.len() >= MAX_ONE_SHOTS {
            if let Some(oldest) = self.one_shots.pop_front() {
                play.system.remove(oldest);
            }
        }
        let seed = self.roll();
        let handle = play.system.spawn(effect, owner, stretch, seed, true, true);
        self.one_shots.push_back(handle);
    }

    /// Let a trail or a flame die out: no new particles, removed once the last one is gone (and counted among the
    /// one-shots, so that one far from the camera cannot pile up).
    fn let_die(&mut self, handle: EffectHandle, system: &mut ParticleSystem) {
        system.terminate(handle);
        while self.one_shots.len() >= MAX_ONE_SHOTS {
            if let Some(oldest) = self.one_shots.pop_front() {
                system.remove(oldest);
            }
        }
        self.one_shots.push_back(handle);
    }

    /// Keep an effect behind every piece of debris that flies and has one: it goes with the
    /// piece and dies out once the piece lies still or is gone.
    pub(crate) fn debris_trails(&mut self, pieces: &[Piece], play: &mut Play<'_>) {
        let flying: BTreeMap<u64, (&Piece, &str, Vec3)> = pieces
            .iter()
            .filter_map(|p| Some((p.id, (p, p.trail.as_deref()?, p.flying()?))))
            .collect();
        let done: Vec<u64> = self
            .pieces
            .keys()
            .copied()
            .filter(|id| !flying.contains_key(id))
            .collect();
        for id in done {
            if let Some(handle) = self.pieces.remove(&id) {
                self.let_die(handle, play.system);
            }
        }
        for (id, (piece, path, velocity)) in flying {
            let rotation = velocity.try_normalize().map_or(Quat::IDENTITY, look_along);
            let owner = Owner {
                velocity,
                ..owner_at(piece.position, rotation)
            };
            if let Some(&handle) = self.pieces.get(&id) {
                play.system.set_owner(handle, owner);
                continue;
            }
            if self.pieces.len() >= MAX_PIECE_TRAILS {
                continue;
            }
            let Some(effect) = Self::effect(play, path) else {
                continue;
            };
            let handle = play
                .system
                .spawn(effect, owner, piece.stretch, mix(id), true, false);
            self.pieces.insert(id, handle);
        }
    }

    /// The trail of a burst projectile ends where it burst.
    fn end_trail(&mut self, burst: &ProjectileBurst, play: &mut Play<'_>) {
        if let Some(handle) = self.trails.remove(&burst.id) {
            play.system.set_owner(
                handle,
                owner_at(burst.position, look_along(burst.direction)),
            );
            self.let_die(handle, play.system);
        }
    }

    /// Start or move the trail of a live projectile (`GetTrailEffect`, `SetupTrailEffect`).
    fn follow(&mut self, view: &ProjectileView, play: &mut Play<'_>) {
        let rotation = view
            .velocity
            .try_normalize()
            .map_or(Quat::IDENTITY, look_along);
        let owner = Owner {
            velocity: view.velocity,
            ..owner_at(view.position, rotation)
        };
        if let Some(&handle) = self.trails.get(&view.id) {
            play.system.set_owner(handle, owner);
            return;
        }
        if self.trails.len() >= MAX_TRAILS {
            return;
        }
        let Some(visual) = self.projectiles.get(&view.source) else {
            return;
        };
        let stretch = visual.stretch_at(view.fire_power);
        // The same alternative however many frames it flies.
        let Some(chosen) = combat_fx_data::pick(&visual.trail, mix(view.id.0)) else {
            return;
        };
        let path = chosen.effect.clone();
        let Some(effect) = Self::effect(play, &path) else {
            return;
        };
        let handle = play
            .system
            .spawn(effect, owner, stretch, mix(view.id.0), true, false);
        self.trails.insert(view.id, handle);
    }

    /// The explosion of a projectile (`SpawnExplosion`) and what its touch throws up of the surface.
    fn burst(&mut self, burst: &ProjectileBurst, play: &mut Play<'_>) {
        let Some(visual) = self.projectiles.get(&burst.source) else {
            return;
        };
        let (explosion, surface_event) = (visual.explosion.clone(), visual.surface_event.clone());
        let rotation = look_along(burst.direction);
        // Open air (a life time that ran out): the surface "normal" is up.
        let normal = burst.contact.map_or(Vec3::Y, |c| c.normal);
        let owner = surface_owner(burst.position, rotation, normal, burst.direction);
        let owner = match burst.contact {
            Some(_) => owner,
            None => Owner {
                direction: Some(Vec3::Y),
                ..owner
            },
        };
        if let Some((path, scale)) = self.choose(&explosion) {
            self.one_shot(&path, owner, scale, play);
        }
        if let Some(contact) = burst.contact
            && contact.collider.is_none()
            && !surface_event.is_empty()
        {
            self.surface_effect(
                &Surface::World(contact.material),
                &surface_event,
                contact.point,
                contact.normal,
                burst.direction,
                1.0,
                play,
            );
        }
    }

    fn impact(&mut self, impact: &SurfaceImpact, play: &mut Play<'_>) {
        self.surface_effect(
            &impact.surface,
            BULLET_HIT_EVENT,
            impact.point,
            impact.normal,
            impact.direction,
            1.0,
            play,
        );
    }

    /// What `material` plays.
    fn surface(&mut self, vfs: &dyn Vfs, material: &str) -> Option<&SurfaceEffects> {
        self.surfaces
            .entry(material.to_ascii_lowercase())
            .or_insert_with(|| match combat_fx_data::surface_effects(vfs, material) {
                Ok(s) => Some(s),
                Err(e) => {
                    tracing::warn!(error = %e, "surface effects not read");
                    None
                }
            })
            .as_ref()
    }

    /// Read what a hit on the model at `model`, which is of `material`, looks like (T03-109).
    pub(crate) fn prepare_surface(
        &mut self,
        vfs: &dyn Vfs,
        model: &str,
        material: Option<String>,
        files: &mut EffectFiles,
    ) {
        self.model_materials
            .insert(model.to_ascii_lowercase(), material.clone());
        if let Some(surface) = material.and_then(|m| self.surface(vfs, &m)) {
            for path in surface.files() {
                load_file(files, vfs, path);
            }
        }
    }

    /// Play what the surface's material has for `event` (`samSpawnEffectForMaterial`: nothing when it has nothing).
    #[allow(clippy::too_many_arguments)]
    fn surface_effect(
        &mut self,
        surface: &Surface,
        event: &str,
        point: Vec3,
        normal: Vec3,
        direction: Vec3,
        stretch: f32,
        play: &mut Play<'_>,
    ) {
        let material = match surface {
            Surface::World(PhysMaterialId(id)) => usize::from(*id)
                .checked_sub(1)
                .and_then(|i| self.materials.get(i))
                .cloned(),
            Surface::Puppet(params) => self
                .puppet(params, play.vfs)
                .and_then(|p| p.surface.clone()),
            Surface::Model(model) => self
                .model_materials
                .entry(model.to_ascii_lowercase())
                .or_insert_with(|| combat_fx_data::model_surface(play.vfs, model))
                .clone(),
        };
        if let Some(material) = material {
            self.material_effect(&material, event, point, normal, direction, stretch, play);
        }
    }

    /// Play what the material file `material` has for `event`, `stretch` times as big as its entry says.
    #[allow(clippy::too_many_arguments)]
    fn material_effect(
        &mut self,
        material: &str,
        event: &str,
        point: Vec3,
        normal: Vec3,
        direction: Vec3,
        stretch: f32,
        play: &mut Play<'_>,
    ) {
        let Some(effects) = self.surface(play.vfs, material) else {
            return;
        };
        let alternatives = effects.event(event).to_vec();
        if let Some((path, scale)) = self.choose(&alternatives) {
            let facing = if normal.dot(direction) > 0.0 {
                -normal
            } else {
                normal
            };
            let rotation = facing.try_normalize().map_or(Quat::IDENTITY, look_along);
            let owner = surface_owner(point, rotation, normal, direction);
            self.one_shot(&path, owner, scale * stretch, play);
        }
    }

    fn puppet(&mut self, params_path: &str, vfs: &dyn Vfs) -> Option<&PuppetEffects> {
        self.puppets
            .entry(params_path.to_string())
            .or_insert_with(|| {
                combat_fx_data::puppet_effects(vfs, params_path)
                    .map_err(|e| tracing::warn!(error = %e, "puppet effects not read"))
                    .ok()
            })
            .as_ref()
    }

    /// Read those of `kinds` for [`Self::puppet`] to find, on the threads of the load if it is one (T02-048).
    fn read_puppets(&mut self, kinds: &[String], vfs: &dyn Vfs) {
        let unread: BTreeSet<&String> = kinds
            .iter()
            .filter(|params| !self.puppets.contains_key(*params))
            .collect();
        let unread: Vec<&String> = unread.into_iter().collect();
        let read = |params: &&String| {
            let mut one = Self::default();
            one.puppet(params, vfs);
            one.puppets
        };
        in_order(&unread, KEPT, read, |_, one| self.puppets.extend(one));
    }

    /// Fights for the same level begun anew: what was read is kept, nothing plays (T02-048).
    pub(crate) fn begun_anew(self) -> Self {
        Self {
            projectiles: self.projectiles,
            surfaces: self.surfaces,
            puppets: self.puppets,
            model_materials: self.model_materials,
            broken: self.broken,
            ..Self::default()
        }
    }

    /// What the model at `model` plays as it breaks, read once.
    fn break_effects(&mut self, vfs: &dyn Vfs, model: &str) -> &[DestructionParticles] {
        self.broken
            .entry(model.to_ascii_lowercase())
            .or_insert_with(|| destruction_of(vfs, model).map_or_else(Vec::new, |c| c.particles))
    }

    /// Read the effect files of the model at `model` now, not in the frame it breaks (T03-046). `config` is its
    /// destruction configuration, `None` for a model without one.
    pub(crate) fn prepare_break(
        &mut self,
        vfs: &dyn Vfs,
        model: &str,
        config: Option<&DestructionConfig>,
        files: &mut EffectFiles,
    ) {
        self.broken
            .entry(model.to_ascii_lowercase())
            .or_insert_with(|| config.map_or_else(Vec::new, |c| c.particles.clone()));
        for alternative in self
            .break_effects(vfs, model)
            .iter()
            .flat_map(|e| &e.alternatives)
        {
            if let Some(path) = &alternative.effect {
                load_file(files, vfs, path);
            }
        }
        // And what its pieces trail as they fly.
        let debris = config.iter().flat_map(|c| &c.debris);
        for piece in debris.flat_map(|d| &d.alternatives) {
            if let Some(path) = &piece.trail {
                load_file(files, vfs, path);
            }
        }
    }

    /// The particle effects of a model that broke (T09-160), at the places its data spreads them.
    fn broke(&mut self, at: &ModelBreak, play: &mut Play<'_>) {
        let effects = self.break_effects(play.vfs, &at.model).to_vec();
        for effect in effects {
            let alternatives: Vec<Weighted> = effect
                .alternatives
                .iter()
                .filter_map(|a| {
                    Some(Weighted {
                        weight: a.weight,
                        effect: a.effect.clone()?,
                        scale: a.scale,
                    })
                })
                .collect();
            let turned = (at.rotation * effect.rotation).normalize();
            for off in spread_places(effect.spread, &mut self.places) {
                let Some((path, scale)) = self.choose(&alternatives) else {
                    continue;
                };
                let position = at.place(effect.translation + effect.rotation * off);
                if !position.is_finite() || !turned.is_finite() {
                    continue;
                }
                self.one_shot(&path, owner_at(position, turned), scale * at.stretch, play);
            }
        }
    }

    /// The burst of a puppet that exploded as it died.
    fn death(&mut self, death: &DeathBurst, play: &mut Play<'_>) {
        let Some(effects) = self.puppet(&death.params_path, play.vfs) else {
            return;
        };
        let bursts = effects.death.clone();
        let (_, rotation, _) = death.transform.to_scale_rotation_translation();
        for burst in bursts {
            let turned = (rotation * burst.rotation).normalize();
            for off in spread_places(burst.spread, &mut self.places) {
                let Some((path, scale)) = self.choose(&burst.alternatives) else {
                    continue;
                };
                let position = death
                    .transform
                    .transform_point3(burst.translation + burst.rotation * off);
                if !position.is_finite() || !turned.is_finite() {
                    continue;
                }
                self.one_shot(
                    &path,
                    owner_at(position, turned),
                    scale * death.stretch,
                    play,
                );
            }
        }
    }

    /// Keep one flame effect per flame of every burning puppet, on its bones (`CFlameEntity::AddFlame`): a new one
    /// takes the free bone nearest to where the flame hit.
    fn burn(
        &mut self,
        burning: &[BurningPuppet],
        bones: &dyn Fn(&BurningPuppet) -> Vec<Vec3>,
        play: &mut Play<'_>,
    ) {
        let out: Vec<EntityId> = self
            .flames
            .keys()
            .copied()
            .filter(|id| !burning.iter().any(|b| b.entity == *id))
            .collect();
        for id in out {
            for flame in self.flames.remove(&id).unwrap_or_default() {
                self.let_die(flame.handle, play.system);
            }
            self.ignitions.remove(&id);
        }
        let Some(look) = self.flame.clone() else {
            return;
        };
        for puppet in burning {
            let points = bones(puppet);
            // The top of its model's box, which `AddFlame` reads the size at (T09-350).
            let top = puppet
                .params_path
                .as_deref()
                .and_then(|p| self.puppet(p, play.vfs))
                .map_or(2.0, |p| p.top)
                * puppet.stretch;
            let middle = puppet.transform.transform_point3(Vec3::ZERO) + Vec3::Y * (top * 0.5);
            let place = |bone: Option<usize>| bone.and_then(|b| points.get(b)).copied();
            let mut flames = self.flames.remove(&puppet.entity).unwrap_or_default();
            while flames.len() > puppet.flames {
                if let Some(flame) = flames.pop() {
                    self.let_die(flame.handle, play.system);
                }
            }
            let drawn: usize = self.flames.values().map(Vec::len).sum();
            while flames.len() < puppet.flames && drawn + flames.len() < MAX_FLAME_EFFECTS {
                let Some(effect) = Self::effect(play, &look.effect) else {
                    break;
                };
                let hit = self
                    .ignitions
                    .get(&puppet.entity)
                    .copied()
                    .unwrap_or(middle);
                // Not the first bone, the skeleton's root (`AddFlame` starts at the second).
                let bone = (usize::from(points.len() > 1)..points.len())
                    .filter(|b| !flames.iter().any(|f| f.bone == Some(*b)))
                    .min_by(|a, b| {
                        points[*a]
                            .distance_squared(hit)
                            .total_cmp(&points[*b].distance_squared(hit))
                    });
                let roll = (self.roll() % 1024) as f32 / 1023.0;
                let position = place(bone).unwrap_or(middle);
                let handle = play.system.spawn(
                    effect,
                    owner_at(position, Quat::IDENTITY),
                    look.size(top, roll),
                    self.roll(),
                    true,
                    false,
                );
                flames.push(Flame { handle, bone });
            }
            for flame in &flames {
                let position = place(flame.bone).unwrap_or(middle);
                play.system
                    .set_owner(flame.handle, owner_at(position, Quat::IDENTITY));
            }
            self.flames.insert(puppet.entity, flames);
        }
    }
}

/// What the player's bubbles under water look like.
fn player_bubbles(vfs: &dyn Vfs) -> Result<Vec<Weighted>, String> {
    let path = VfsPath::new(PLAYER_MODEL).map_err(|e| e.to_string())?;
    let bytes = vfs
        .read(&path)
        .map_err(|e| format!("{PLAYER_MODEL}: {e}"))?;
    combat_fx_data::model_effects(vfs, &bytes, BUBBLES_EVENT)
}

/// The world positions of the bones of a model with `skeleton`: its model-to-world matrix applied to each bone's place in
/// the `palette` of bone-to-model matrices. What stands behind the bones in it are the weights of the model's shapes
/// (T04-166), which are no places.
pub(crate) fn bone_points(transform: Mat4, skeleton: &SkeletonData, palette: &[Mat4]) -> Vec<Vec3> {
    let bones = skeleton.bones().len();
    (palette.iter().take(bones))
        .map(|b| transform.transform_point3(b.transform_point3(Vec3::ZERO)))
        .filter(|p| p.is_finite())
        .collect()
}

#[cfg(test)]
impl CombatParticles {
    /// Everything that was read for the fights, written out (T02-048).
    pub(crate) fn fingerprint(&self, out: &mut dyn std::fmt::Write) -> std::fmt::Result {
        write!(out, "{:?}", (&self.projectiles, &self.materials))?;
        write!(out, "{:?}", (&self.surfaces, &self.puppets))?;
        write!(out, "{:?}", (&self.flame, &self.bubbles))
    }
}

#[cfg(test)]
#[path = "combat_particles_tests.rs"]
pub(crate) mod tests;
