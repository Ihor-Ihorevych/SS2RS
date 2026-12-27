//! The session's side of scenery that breaks (T09-163, T09-027c, `entities_breakables`): the
//! scene is given the models its breakable placements turn into, the game its roster, and the
//! static collision world follows the breaks.

use std::collections::{BTreeMap, BTreeSet};

use ss2_core::crew::{KEPT, in_order, once};
use ss2_core::math::Vec3;
use ss2_render_api::{Aabb, Transform};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::load::{LoadOptions, SubstituteModels};
use ss2_world::scene::{Breakable, CollisionData, LevelScene, ModelData, PhaseClips, PlacementRef};

use super::PlaySession;
use crate::entities::{GameplayWorld, StaticSetup};
use crate::props::{BreakClips, PhaseData, moving_destruction_chain};

/// A destruction chain, with what the phase after each plays.
type Chain = Vec<(PhaseData, BreakClips)>;

/// The destruction chains read so far, by model file.
#[derive(Default)]
struct Chains(BTreeMap<String, Chain>);

impl Chains {
    fn of(&mut self, vfs: &dyn Vfs, model: &str) -> Vec<PhaseData> {
        let chain = self.moving(vfs, model);
        chain.iter().map(|(phase, _)| phase.clone()).collect()
    }

    /// [`Self::of`], with what each phase plays (T09-906).
    fn moving(&mut self, vfs: &dyn Vfs, model: &str) -> &Chain {
        self.0
            .entry(model.to_string())
            .or_insert_with(|| Self::read(vfs, model))
    }

    /// The chain of `model`, read once for a load: what the scene adds and what the game's roster keeps both ask.
    fn read(vfs: &dyn Vfs, model: &str) -> Chain {
        let chain = once("destruction chain", model, || {
            moving_destruction_chain(vfs, model)
        });
        chain.to_vec()
    }

    /// Read the chains of `models` for [`Self::of`] to find (T02-048).
    fn read_ahead(&mut self, vfs: &dyn Vfs, models: BTreeSet<&str>) {
        let models: Vec<&str> = models.into_iter().collect();
        let read = |model: &&str| Self::read(vfs, model);
        in_order(&models, KEPT, read, |model, chain| {
            self.0.insert((*model).to_string(), chain);
        });
    }
}

/// The movable placements of `scene` as `(entity serial, model name, transform)`; those of no
/// entity are left out.
fn movable_models(scene: &LevelScene) -> Vec<(u32, &str, Transform)> {
    let fixed = scene.movable.instances.iter().map(|i| {
        let model = scene.models.get(i.model as usize);
        (i.entity, model.map(|m| m.name.as_str()), i.transform)
    });
    let animated = scene.movable.skinned_instances.iter().map(|i| {
        let model = scene.skinned_models.get(i.model as usize);
        (i.entity, model.map(|m| m.name.as_str()), i.transform)
    });
    fixed
        .chain(animated)
        .filter_map(|(serial, model, at)| Some((serial?, model?, at)))
        .collect()
}

/// The model of baked placement `at`: its name and what it collides with.
fn placed_model(scene: &LevelScene, at: PlacementRef) -> Option<(&str, Option<&CollisionData>)> {
    match at {
        PlacementRef::Static(i) => {
            let inst = scene.instances.get(i)?;
            let model = scene.models.get(inst.model as usize)?;
            Some((&model.name, scene.static_collision(inst)))
        }
        PlacementRef::Animated(i) => {
            let inst = scene.skinned_instances.get(i)?;
            let model = scene.skinned_models.get(inst.model as usize)?;
            Some((&model.name, scene.animated_collision(inst)))
        }
    }
}

/// What baked placement `at` draws, for one without a skeleton.
fn drawn_model(scene: &LevelScene, at: PlacementRef) -> Option<&ModelData> {
    match at {
        PlacementRef::Static(i) => scene.models.get(scene.instances.get(i)?.model as usize),
        PlacementRef::Animated(_) => None,
    }
}

/// What the game's roster needs of the static models of `serials`, which cannot break and are to tell of a hit
/// (T09-261).
fn telling_setups(scene: &LevelScene, serials: &BTreeSet<u32>) -> Vec<StaticSetup> {
    let mut setups: BTreeMap<u32, StaticSetup> = BTreeMap::new();
    // Set apart: hit by the boxes of its parts.
    for (serial, model, at) in movable_models(scene) {
        if serials.contains(&serial) {
            let is = |m: &&ModelData| m.name.eq_ignore_ascii_case(model);
            let fixed = scene.models.iter().find(is);
            let animated = scene
                .skinned_models
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(model));
            let collision = scene
                .own_hulls
                .get(&serial)
                .map(|own| &own.collision)
                .or_else(|| fixed.and_then(|m| m.collision.as_ref()))
                .or_else(|| animated.and_then(|m| m.collision.as_ref()));
            let bounds = bounds_of(collision, fixed, at)
                .unwrap_or_else(|| Aabb::new(at.translation, at.translation));
            setups
                .entry(serial)
                .or_insert_with(|| StaticSetup::telling(serial, model, bounds, 0..0));
        }
    }
    if serials.iter().all(|s| setups.contains_key(s)) {
        return setups.into_values().collect();
    }
    // Baked: hit by its triangles of the static world.
    let owners = ss2_world::collision::entity_triangles(scene).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "T09-261: no owners of the level's collision");
        Vec::new()
    });
    let fixed = (0..scene.instances.len()).map(PlacementRef::Static);
    let animated = (0..scene.skinned_instances.len()).map(PlacementRef::Animated);
    for placement in fixed.chain(animated) {
        let Some((at, _, Some(serial))) = scene.placement(placement) else {
            continue;
        };
        if !serials.contains(&serial) || setups.contains_key(&serial) {
            continue;
        }
        let Some((model, collision)) = placed_model(scene, placement) else {
            continue;
        };
        let bounds = bounds_of(collision, drawn_model(scene, placement), at)
            .unwrap_or_else(|| Aabb::new(at.translation, at.translation));
        // The triangles of its placements one after another.
        let triangles = owners
            .iter()
            .filter(|(owner, _)| *owner == serial)
            .map(|(_, range)| range.clone())
            .reduce(|a, b| if a.end == b.start { a.start..b.end } else { a })
            .unwrap_or(0..0);
        setups.insert(
            serial,
            StaticSetup::telling(serial, model, bounds, triangles),
        );
    }
    setups.into_values().collect()
}

/// The box around `collision` (or, without it, around what `model` draws) placed at `at`: around
/// the turned shape itself, not around its turned box, which would be up to 1.4 times as wide.
fn bounds_of(
    collision: Option<&CollisionData>,
    model: Option<&ModelData>,
    at: Transform,
) -> Option<Aabb> {
    let matrix = at.matrix();
    let place = |p: Vec3| matrix.transform_point3(p);
    match collision {
        Some(c) => Aabb::from_points(c.positions.iter().copied().map(place)),
        None => Aabb::from_points(
            model?
                .parts
                .iter()
                .flat_map(|p| p.mesh.vertices.iter().map(|v| place(v.position.into()))),
        ),
    }
}

/// T09-027c/T09-163: give `scene` what its breakable placements turn into. A placement the scene
/// set apart (a script's or a mover's) gets each later model of its destruction chain as one
/// more movable placement at the same place; a baked one becomes a
/// [`Breakable`]. Call after [`LevelScene::detach_entities`] and before the collision world is
/// built. Returns how many placements can break.
pub fn add_destruction_substitutes(vfs: &dyn Vfs, scene: &mut LevelScene) -> usize {
    let mut chains = Chains::default();
    let options = LoadOptions::default();
    let fixed = (0..scene.instances.len()).map(PlacementRef::Static);
    let animated = (0..scene.skinned_instances.len()).map(PlacementRef::Animated);
    let named = fixed
        .chain(animated)
        .filter(|&at| scene.placement(at).is_some_and(|p| p.2.is_some()))
        .filter_map(|at| Some(placed_model(scene, at)?.0));
    let apart = movable_models(scene).into_iter().map(|(_, model, _)| model);
    chains.read_ahead(vfs, named.chain(apart).collect());

    // The placements set apart.
    let mut apart: BTreeMap<u32, (Vec<PhaseData>, Transform)> = BTreeMap::new();
    for (serial, model, at) in movable_models(scene) {
        let chain = chains.of(vfs, model);
        if !chain.is_empty() {
            apart.insert(serial, (chain, at));
        }
    }
    let mut count = apart.len();
    let later = apart.values().flat_map(|(chain, _)| chain.iter().skip(1));
    let later: Vec<VfsPath> = later.filter_map(|p| VfsPath::new(&p.model).ok()).collect();
    let mut later = SubstituteModels::read(vfs, &later, &options);
    for (serial, (chain, at)) in &apart {
        for phase in chain.iter().skip(1) {
            let added = VfsPath::new(&phase.model)
                .and_then(|p| scene.add_movable_substitute(&mut later, &p, *at, *serial));
            if let Err(e) = added {
                tracing::warn!(error = %e, path = %phase.model, "T09-027c: a substitute model could not be read");
                break;
            }
        }
    }

    // The baked ones.
    let fixed = (0..scene.instances.len()).map(PlacementRef::Static);
    let animated = (0..scene.skinned_instances.len()).map(PlacementRef::Animated);
    let baked: Vec<(PlacementRef, Chain)> = fixed
        .chain(animated)
        .filter_map(|at| {
            scene.placement(at)?.2?;
            let chain = chains.moving(vfs, placed_model(scene, at)?.0);
            (!chain.is_empty()).then(|| (at, chain.clone()))
        })
        .collect();
    let mut wanted: Vec<&str> = baked
        .iter()
        .flat_map(|(_, chain)| chain.iter().skip(1).map(|(p, _)| p.model.as_str()))
        .collect();
    // T09-906: those that shake or sway once they stand there.
    let moves: BTreeSet<VfsPath> = baked
        .iter()
        .flat_map(|(_, chain)| chain.windows(2))
        .filter(|pair| !pair[0].1.is_empty())
        .filter_map(|pair| VfsPath::new(&pair[1].0.model).ok())
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    let paths: Vec<(String, VfsPath)> = wanted
        .into_iter()
        .filter_map(|m| Some((m.to_string(), VfsPath::new(m).ok()?)))
        .collect();
    let files: Vec<VfsPath> = paths.iter().map(|(_, p)| p.clone()).collect();
    let mut models: BTreeMap<&str, (u32, Option<u32>)> = BTreeMap::new();
    let added = scene.add_moving_models(vfs, &files, &options, &|path| moves.contains(path));
    for ((name, _), added) in paths.iter().zip(added) {
        match added {
            Ok(index) => {
                models.insert(name, index);
            }
            Err(e) => {
                tracing::warn!(error = %e, path = %name, "T09-163: a substitute model could not be read");
            }
        }
    }
    count += baked.len();
    let breakables = baked.iter().map(|(placement, chain)| {
        let later = chain.windows(2).map_while(|pair| {
            let &(still, moving) = models.get(pair[1].0.model.as_str())?;
            Some((
                still,
                moving.and_then(|m| phase_clips(scene, m, &pair[0].1)),
            ))
        });
        let (phases, moving) = later.unzip();
        Breakable {
            placement: *placement,
            phases,
            moving,
        }
    });
    scene.breakables = breakables.collect();
    count
}

/// The animations `clips` names of the animated build `model` (T09-906); `None` when it has neither.
fn phase_clips(scene: &LevelScene, model: u32, clips: &BreakClips) -> Option<PhaseClips> {
    let animations = &scene.skinned_models.get(model as usize)?.animations;
    let find = |name: &Option<String>| {
        let name = name.as_deref()?;
        let at = animations
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(name));
        at.map(|at| at as u32)
    };
    let (shake, sway) = (find(&clips.shake), find(&clips.sway));
    (shake.is_some() || sway.is_some()).then_some(PhaseClips { model, shake, sway })
}

/// What the game's roster needs of every placement of `scene` that can break.
fn static_setups(vfs: &dyn Vfs, scene: &LevelScene) -> Vec<StaticSetup> {
    let mut chains = Chains::default();
    let ranges = ss2_world::collision::breakable_triangles(scene).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "T09-163: the breakable placements have no collision");
        Vec::new()
    });
    let mut setups = Vec::new();
    for (index, breakable) in scene.breakables.iter().enumerate() {
        let Some((at, _, Some(serial))) = scene.placement(breakable.placement) else {
            continue;
        };
        let Some((name, collision)) = placed_model(scene, breakable.placement) else {
            continue;
        };
        let mut phases = chains.of(vfs, name);
        phases.truncate(breakable.phases.len() + 1);
        let first = bounds_of(collision, drawn_model(scene, breakable.placement), at)
            .unwrap_or_else(|| Aabb::new(at.translation, at.translation));
        let later = breakable.phases.iter().map(|&m| {
            let model = scene.models.get(m as usize);
            let collision = model.and_then(|m| m.collision.as_ref());
            bounds_of(collision, model, at).unwrap_or(first)
        });
        let bounds = std::iter::once(first).chain(later).collect();
        setups.push(StaticSetup {
            serial,
            bounds,
            triangles: ranges.get(index).cloned().unwrap_or_default(),
            scene_index: Some(index),
            stretch: at.scale.y,
            phases,
        });
    }
    // The ones set apart: the chain of an entity is the longest of its placements' (the others
    // are its later phases').
    let movable = movable_models(scene);
    let mut apart: BTreeMap<u32, (Vec<PhaseData>, Transform)> = BTreeMap::new();
    for &(serial, model, at) in &movable {
        let chain = chains.of(vfs, model);
        if apart.get(&serial).map_or(0, |(c, _)| c.len()) < chain.len() {
            apart.insert(serial, (chain, at));
        }
    }
    for (serial, (phases, at)) in apart {
        let bounds = phases
            .iter()
            .enumerate()
            .map(|(k, phase)| {
                let is = |m: &&ModelData| m.name.eq_ignore_ascii_case(&phase.model);
                let model = scene.models.iter().find(is);
                let animated = scene
                    .skinned_models
                    .iter()
                    .find(|m| m.name.eq_ignore_ascii_case(&phase.model));
                // The hulls of the entity's own are those of its whole phase.
                let own = scene.own_hulls.get(&serial).filter(|_| k == 0);
                let collision = own
                    .map(|own| &own.collision)
                    .or_else(|| model.and_then(|m| m.collision.as_ref()))
                    .or_else(|| animated.and_then(|m| m.collision.as_ref()));
                bounds_of(collision, model, at)
                    .unwrap_or_else(|| Aabb::new(at.translation, at.translation))
            })
            .collect();
        setups.push(StaticSetup {
            serial,
            bounds,
            triangles: Vec::new(),
            scene_index: None,
            stretch: at.scale.y,
            phases,
        });
    }
    setups
}

/// Give `gameplay` the breakable static models of `scene`, whose placements it has taken over
/// ([`GameplayWorld::register_mover_parts`]): from then on one that was set apart is drawn as the phase it is at, and the
/// models it breaks into are not there yet. Returns how many can break. A session does it in
/// [`PlaySession::resolve_macro_files`]; a picture of a level without a session calls it itself (T04-160).
pub fn register_destruction(
    gameplay: &mut GameplayWorld,
    vfs: &dyn Vfs,
    scene: &LevelScene,
) -> usize {
    gameplay.register_static_breakables(static_setups(vfs, scene))
}

impl PlaySession {
    /// Give the game the level's breakable static models. Part of
    /// [`PlaySession::resolve_macro_files`].
    pub(super) fn resolve_static_destruction(&mut self, vfs: &dyn Vfs) {
        let taken = register_destruction(&mut self.gameplay, vfs, &self.scene);
        // T09-740: what a fighter dies on.
        match ss2_world::collision::entity_triangles(&self.scene) {
            Ok(owners) => self.gameplay.register_static_owners(&owners),
            Err(e) => tracing::warn!(error = %e, "T09-740: no owners of the level's collision"),
        }
        if taken > 0 {
            tracing::info!(models = taken, "static models that can break");
        }
    }

    /// Make the breaks asked for and let the static collision world follow them.
    pub(super) fn settle_scenery(&mut self) {
        // T09-261: what a script asked to tell of a hit.
        let asked = self.gameplay.take_unheard_statics();
        if !asked.is_empty() {
            let setups = telling_setups(&self.scene, &asked);
            self.gameplay.register_static_breakables(setups);
        }
        let changes = self.gameplay.settle_scenery();
        self.physics.set_static_solid(&changes);
    }
}

#[cfg(test)]
#[path = "play_scenery_tests.rs"]
mod level_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_core::math::Quat;

    /// T09-789: a palm leaning and turned has the box of its own points; the box of its turned
    /// box was up to 1.4 times as wide and stopped the dropships of `1_1`.
    #[test]
    fn a_turned_model_has_a_box_as_wide_as_itself() {
        // A diamond: turned by 45 degrees it is a square of half its width by the root of two.
        let palm = CollisionData {
            positions: vec![
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(-10.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 10.0),
                Vec3::new(0.0, 30.0, -10.0),
            ],
            ..CollisionData::default()
        };
        let at = Transform {
            translation: Vec3::new(100.0, 0.0, 0.0),
            rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
            ..Transform::default()
        };
        let b = bounds_of(Some(&palm), None, at).unwrap();
        let half = 10.0 / std::f32::consts::SQRT_2;
        assert!((b.max.x - 100.0 - half).abs() < 1e-3, "{b:?}");
        assert!((b.min.z + half).abs() < 1e-3, "{b:?}");
        assert_eq!((b.min.y, b.max.y), (0.0, 30.0));
    }
}
