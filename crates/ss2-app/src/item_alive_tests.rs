use super::super::ItemModel;
use super::*;
use ss2_world::scene::test_skinned_bar;

/// The test bar with clips of the given names, each lasting `seconds`.
fn model(names: &[&str], seconds: f32) -> SkinnedModelData {
    let mut model = test_skinned_bar();
    let clip = model.animations[0].clone();
    model.animations = names
        .iter()
        .map(|n| ss2_world::scene::SkeletalAnimation {
            name: (*n).to_string(),
            duration: seconds,
            ..clip.clone()
        })
        .collect();
    model
}

fn names(all: &[(u32, &str)]) -> Vec<(u32, String)> {
    all.iter().map(|(w, n)| (*w, (*n).to_string())).collect()
}

/// An animated build whose clip is the second of the model, with nothing to draw.
fn build() -> AliveBuild {
    let skinned = model(&["Rest", "Idle"], 16.0);
    let life = Life::of(&names(&[(1, "Idle")]), &skinned);
    AliveBuild {
        skinned,
        draws: Vec::new(),
        life,
    }
}

/// A model of an item that draws nothing, with the animated build `alive` if any.
fn item(alive: Option<AliveBuild>) -> ItemModel {
    ItemModel {
        model: ss2_world::scene::ModelData {
            lods: Default::default(),
            cull: None,
            fade_distance: 0.0,
            name: String::new(),
            parts: Vec::new(),
            collision: None,
        },
        meshes: Vec::new(),
        glass: Vec::new(),
        textures: Vec::new(),
        materials: Vec::new(),
        local_offset: Mat4::IDENTITY,
        motion: None,
        bounds: None,
        alive,
    }
}

/// A cache that knows `path` as the wrapper of an item with an animated build, and one that does not for `still`.
fn cache(path: &str, still: &str) -> ItemModelCache {
    let mut cache = ItemModelCache::new();
    cache
        .models
        .insert(path.to_owned(), vec![item(Some(build()))]);
    cache.models.insert(still.to_owned(), vec![item(None)]);
    cache.note_alive(path);
    cache.note_alive(still);
    cache
}

const KLODOVIK: &str = "Klodovik_Item.mdl";
const HEALTH: &str = "Medium_Item.mdl";

fn world_with(models: &[&str]) -> GameplayWorld {
    let mut world = GameplayWorld::new();
    for (i, model) in models.iter().enumerate() {
        world
            .throw_item(
                "SHealthItemMEntity",
                Some(model),
                Vec3::new(i as f32, 0.0, 0.0),
                Vec3::ZERO,
            )
            .expect("an item");
    }
    world
}

#[test]
fn a_model_with_the_clip_is_animated_and_one_without_is_still() {
    let skinned = model(&["Rest", "Idle"], 16.0);
    // The scheme's term stands for a clip that the model has: animated.
    assert!(animated(Life::of(&names(&[(1, "Idle")]), &skinned)).is_some());
    // It names none the model has, or the scheme has no such term: still.
    assert!(animated(Life::of(&names(&[(1, "Alive")]), &skinned)).is_none());
    assert!(animated(Life::of(&[], &skinned)).is_none());
    assert!(animated(Life::default()).is_none());
}

#[test]
fn the_clip_is_the_same_at_every_frame_rate() {
    let build = build();
    let item = EntityId::new(3, 0);
    let born = 2.0;
    let at = |time: f32| moment_at(&build, build.playing(item, born), time);
    // The same moment of the clip however many frames it took to reach the time, and a pass later.
    let after = |frames: u32, rate: u32| (f64::from(frames) / f64::from(rate)) as f32;
    assert_eq!(at(3.0), at(after(90, 30)));
    assert_eq!(at(3.0), at(after(360, 120)));
    assert_eq!(at(3.0), at(3.0 + 16.0));
    // And it moves: another time is another moment, the clip loops (not held at its end).
    assert_ne!(at(3.0), at(3.5));
    assert_ne!(at(born as f32 + 15.9), at(born as f32 + 16.1));
    let held = AnimationPlayer::once(1, born as f32);
    assert_ne!(
        moment_at(&build, Some(held), 40.0),
        at(40.0),
        "a looping clip is not the one held at its end"
    );
}

#[test]
fn the_pool_is_gathered_anew_when_one_of_them_comes_or_goes() {
    let mut cache = cache(KLODOVIK, HEALTH);
    let mut draws = PoolDraws::after(0);
    let world = world_with(&[KLODOVIK, HEALTH, KLODOVIK]);
    // Nothing was gathered yet.
    assert!(cache.alive_stale(&world));
    cache.add_alive(&world, &mut draws, 5.0);
    assert_eq!(
        cache.alive.entries.len(),
        2,
        "the two parrots, not the pack of health"
    );
    assert!(!cache.alive_stale(&world));
    // A health pack that comes makes no difference, another parrot does.
    let mut more = world_with(&[KLODOVIK, HEALTH, KLODOVIK]);
    cache.add_alive(&more, &mut draws, 5.0);
    more.throw_item("SHealthItemMEntity", Some(HEALTH), Vec3::ZERO, Vec3::ZERO)
        .expect("an item");
    assert!(!cache.alive_stale(&more));
    more.throw_item("SHealthItemMEntity", Some(KLODOVIK), Vec3::ZERO, Vec3::ZERO)
        .expect("an item");
    assert!(cache.alive_stale(&more));
    // One that was picked up: the world without it.
    assert!(cache.alive_stale(&world_with(&[HEALTH])));
}

#[test]
fn an_item_that_returns_starts_its_clip_afresh() {
    let mut cache = cache(KLODOVIK, HEALTH);
    let mut draws = PoolDraws::after(0);
    let with = world_with(&[KLODOVIK]);
    cache.add_alive(&with, &mut draws, 5.0);
    let item = cache.alive.entries[0].entity;
    assert_eq!(cache.born.get(&item), Some(&5.0));
    // It goes, and the pool is gathered without it.
    cache.add_alive(&world_with(&[HEALTH]), &mut draws, 9.0);
    assert!(cache.alive.entries.is_empty());
    assert!(!cache.born.contains_key(&item));
    // It is made again, at 12 seconds.
    cache.add_alive(&with, &mut draws, 12.0);
    assert_eq!(cache.born.get(&item), Some(&12.0));
}

#[test]
fn items_without_a_clip_cost_nothing() {
    let mut cache = ItemModelCache::new();
    let world = world_with(&[HEALTH, HEALTH]);
    let mut draws = PoolDraws::after(7);
    assert!(!cache.alive_stale(&world));
    cache.add_alive(&world, &mut draws, 1.0);
    assert_eq!(draws.next(), 7, "nothing added to the pool");
    assert!(cache.alive.entries.is_empty());
    // Even with a model of one in the cache, an item of another model is not looked at.
    let mut cache = self::cache(KLODOVIK, HEALTH);
    cache.add_alive(&world, &mut draws, 1.0);
    assert!(cache.alive.entries.is_empty());
    assert!(!cache.alive_stale(&world));
}

#[test]
fn an_item_is_drawn_where_its_slot_is_and_nowhere_while_its_group_is_not() {
    let mut model = item(Some(build()));
    model.local_offset = Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0));
    let stands = Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0));
    let at = placement(&model, stands, 3.0, false);
    assert_eq!(at.transform_point3(Vec3::ZERO), Vec3::new(10.0, 0.5, 0.0));
    let nowhere = placement(&model, stands, 3.0, true);
    assert_eq!(nowhere.transform_point3(Vec3::ONE), Vec3::ZERO);
}
