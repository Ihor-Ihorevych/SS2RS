//! Data-gated (skips without `SS2_DATA_DIR`): a walking player picks up the retail items it stands
//! at, through the same session calls the app makes (`PlaySession::update`, then
//! `PlaySession::collect_pickups`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::math::{Vec2, Vec3};
use ss2_game::ai::AiProfile;
use ss2_game::entities::{GameplayWorld, ItemRuntime};
use ss2_game::free_body::Motion;
use ss2_game::hull::Hull;
use ss2_game::items::{ItemEffect, STANDARD_ITEM_HULL, touches_item};
use ss2_game::play::{PLAYER_TARGET, PlayInput, PlaySession};
use ss2_game::player_hull::{
    PLAYER_HULL_CROUCH_HEIGHT, PLAYER_HULL_HEIGHT, PLAYER_HULL_RADIUS, PlayerHull,
};
use ss2_game::projectile::{DamageHit, DamageType};
use ss2_game::triggers::Toucher;
use ss2_meta::{Container, Value};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{ColliderId, QueryFilter, QueryWorld, SpatialQuery};
use ss2_sim::{EntityId, SpawnReport};
use ss2_vfs::levels::discover_levels;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

const DT: f32 = 1.0 / 60.0;

/// A level set up the way the app enters it (`App::enter_play`).
struct Level {
    session: PlaySession,
    report: SpawnReport,
    /// The level's static collision, for finding floors.
    floors: QueryWorld,
}

fn enter(vfs: &(dyn Vfs + Send + Sync), id: &str) -> Level {
    let levels = discover_levels(vfs).unwrap();
    let info = levels.iter().find(|l| l.id == id).unwrap();
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let scene = load_level(vfs, &info.wld, &options, &mut |_| {}).unwrap();
    let physics = build_static(&scene).unwrap();
    let floors = build_static(&scene).unwrap();
    let bytes = vfs.read(&info.wld).unwrap();
    let mut session = PlaySession::new(Arc::new(scene), physics);
    let report = session.spawn_gameplay_entities(&bytes).unwrap();
    session.resolve_enemy_attacks(vfs);
    session.resolve_kill_scores(vfs);
    session.resolve_macro_files(vfs);
    session.respawn();
    // The first update boots the level's scripts.
    session.update(&PlayInput::default(), DT);
    Level {
        session,
        report,
        floors,
    }
}

/// The floor under `at`: the first static surface a ray from just above it meets.
fn floor_under(floors: &QueryWorld, at: Vec3) -> Option<f32> {
    let ray = Ray::new(at + Vec3::Y * 0.3, Vec3::NEG_Y)?;
    let statics = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    floors.raycast(&ray, 200.0, &statics).map(|h| h.point.y)
}

/// Every item now in the world, with the effect its class grants.
fn items(session: &PlaySession) -> Vec<(EntityId, Vec3, ItemEffect)> {
    let world = session.gameplay();
    world
        .alive_items()
        .zip(world.item_effects())
        .map(|(i, e)| (i.entity, i.position, e))
        .collect()
}

/// Make one copy from every item spawner of the level (what a script's spawn command does).
fn spawn_every_spawner_item(level: &mut Level) {
    for &(_, id) in &level.report.entities {
        if let Some(id) = id {
            let _ = level.session.gameplay_mut().trigger_spawner_spawn_one(id);
        }
    }
}

#[test]
fn a_walking_player_picks_up_the_health_items_of_the_jungle() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut level = enter(&vfs, "1_1_jungle");
    spawn_every_spawner_item(&mut level);
    let on_floor: Vec<(EntityId, Vec3, f32)> = items(&level.session)
        .into_iter()
        .filter(|(_, _, e)| matches!(e, ItemEffect::Health { .. }))
        .filter_map(|(id, at, _)| {
            let floor = floor_under(&level.floors, at)?;
            ((at.y - floor).abs() < 0.3).then_some((id, at, floor))
        })
        .collect();
    assert!(!on_floor.is_empty(), "the jungle has health on the ground");
    let mut missed = Vec::new();
    for &(id, at, floor) in &on_floor {
        if !items(&level.session).iter().any(|i| i.0 == id) {
            continue; // taken together with a neighbour
        }
        level.session.teleport(Vec3::new(at.x, floor, at.z));
        for _ in 0..3 {
            level.session.update(&PlayInput::default(), DT);
        }
        level.session.set_vitals(10.0, 0.0);
        level.session.collect_pickups(None);
        let taken = !items(&level.session).iter().any(|i| i.0 == id);
        println!(
            "health item at {at:.2?}: floor {floor:.2}, feet {:.2?}, taken {taken}, health {}",
            level.session.feet(),
            level.session.health()
        );
        if !taken || level.session.health() <= 10.0 {
            missed.push(at);
        }
    }
    assert!(
        missed.is_empty(),
        "{} of {} health items on the floor were not picked up by walking: {missed:.2?}",
        missed.len(),
        on_floor.len()
    );
}

fn kind(effect: ItemEffect) -> &'static str {
    match effect {
        ItemEffect::Health { .. } => "health",
        ItemEffect::Armor { .. } => "armour",
        ItemEffect::Ammo { .. } | ItemEffect::AmmoPack { .. } => "ammunition",
        ItemEffect::Weapon { .. } | ItemEffect::ComboWeapons { .. } => "weapon",
        ItemEffect::Treasure { .. } => "treasure",
        ItemEffect::Life => "extra life",
        ItemEffect::PowerUp(_) => "power-up",
        ItemEffect::Key => "key",
        ItemEffect::Repair { .. } => "repair",
    }
}

#[derive(Default)]
struct Count {
    items: usize,
    made: usize,
    settled: usize,
}

/// Whether a player standing on the floor under an item with the model-to-world matrix `matrix`
/// at `at` touches it, and that floor: the static level first; else a mover, a door or a prop
/// under it; else a floor the item lies a little under.
fn standing_reach(
    physics: &QueryWorld,
    at: Vec3,
    matrix: ss2_core::math::Mat4,
    hull: &Hull,
) -> Option<(bool, f32)> {
    let floor = floor_under(physics, at)
        .or_else(|| {
            let ray = Ray::new(at + Vec3::Y * 0.3, Vec3::NEG_Y)?;
            let all = QueryFilter {
                mask: ss2_physics::spatial::Layers(!ss2_game::hull::PUPPET_LAYER.0),
                ..QueryFilter::default()
            };
            physics.raycast(&ray, 200.0, &all).map(|h| h.point.y)
        })
        .or_else(|| floor_below(physics, at + Vec3::Y * 2.5, 2.5))?;
    let feet = Vec3::new(at.x, floor, at.z);
    Some((
        touches_item(matrix, hull, &PlayerHull::standing(feet)),
        floor,
    ))
}

/// A floor beside `at` (within 1.4 m of it, no more than 3 m under it) from which a standing
/// player touches the item: an item resting on an edge, against a wall or in a hollow is taken from
/// the ground next to it.
fn reach_from_beside(
    physics: &QueryWorld,
    at: Vec3,
    matrix: ss2_core::math::Mat4,
    hull: &Hull,
) -> bool {
    (0..16).any(|i| {
        let angle = i as f32 * std::f32::consts::TAU / 16.0;
        [0.5, 1.0, 1.4].into_iter().any(|r| {
            let from = at + Vec3::new(angle.cos() * r, 1.5, angle.sin() * r);
            floors_in_column(physics, from.x, from.z, from.y, at.y - 3.0)
                .into_iter()
                .any(|y| {
                    let feet = Vec3::new(from.x, y, from.z);
                    touches_item(matrix, hull, &PlayerHull::standing(feet))
                })
        })
    })
}

/// Hit the props `near` with the player's blasts, once for every phase a prop may have. A prop
/// whose model gives it no health takes nothing and stays.
fn blast_props(world: &mut GameplayWorld, near: &[ColliderId]) {
    for _ in 0..8 {
        for target in world.damage_targets_mut() {
            if near.contains(&target.collider_id()) {
                let point = target.position();
                target.receive_damage(DamageHit {
                    impulse: None,
                    amount: 100_000.0,
                    damage_type: DamageType::Explosion,
                    dealer: PLAYER_TARGET,
                    direction: Vec3::ZERO,
                    point,
                });
            }
        }
        world.sync_deaths();
    }
}

/// Every item of every campaign level, placed ones and one copy from every item spawner, after the
/// items' bodies have come to rest, against a player standing on the floor under each.
#[test]
fn every_item_of_the_campaign_comes_to_rest_where_a_standing_player_takes_it() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let mut table: BTreeMap<(&str, &str), Count> = BTreeMap::new();
    let mut unreached = Vec::new();
    let mut wrong = Vec::new();
    let (mut moving, mut thrown, mut beside) = (0usize, 0usize, 0usize);
    let mut fell = Vec::new();
    let campaign = levels.iter().filter(|l| l.group != "multiplayer");
    for info in campaign {
        let scene = load_level(&vfs, &info.wld, &options, &mut |_| {}).unwrap();
        let mut physics = build_static(&scene).unwrap();
        let bytes = vfs.read(&info.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.set_gravity(scene.gravity);
        let report = world.spawn_level(&bytes).unwrap();
        world.resolve_enemy_attacks(&vfs, &AiProfile::default());
        world.register_mover_parts(&scene);
        physics.set_dynamic(world.colliders());
        let placed: BTreeSet<EntityId> = world.alive_items().map(|i| i.entity).collect();
        for &(_, id) in &report.entities {
            if let Some(id) = id {
                let _ = world.trigger_spawner_spawn_one(id);
            }
        }
        // The spawner items' puppets and props are in the way of nothing that is measured here;
        // the colliders stay the level's own.
        let made: BTreeMap<EntityId, ItemRuntime> =
            world.alive_items().map(|i| (i.entity, i.clone())).collect();
        thrown += made
            .values()
            .filter(|i| i.body.velocity() != Vec3::ZERO)
            .count();
        world.settle_items(&physics, 60.0);
        for i in world.alive_items() {
            if matches!(i.body.motion(), Motion::Loose | Motion::Moving) {
                println!(
                    "still moving: {} {:.2?} v {:.2?}",
                    info.id,
                    i.position,
                    i.body.velocity()
                );
            }
        }
        moving += world.moving_item_count();
        // What lies on or in a prop out of reach: hit the props round it as the game's player
        // could (a crate breaks, a hanging platform swings down, any other prop that cannot be
        // hurt stays) and let the items fall again.
        let high: Vec<Vec3> = world
            .alive_items()
            .filter(|i| {
                matches!(
                    i.body.motion(),
                    Motion::Held(_) | Motion::Resting { on_moving: true }
                ) && !standing_reach(&physics, i.position, i.model_transform, &i.hull)
                    .is_some_and(|r| r.0)
            })
            .map(|i| i.position)
            .collect();
        let near: Vec<ColliderId> = world
            .alive_props()
            .filter(|p| {
                let at = p.model_transform.w_axis.truncate();
                high.iter()
                    .any(|h| Vec2::new(h.x - at.x, h.z - at.z).length() < 6.0)
            })
            .map(|p| ColliderId(p.entity.to_u64()))
            .collect();
        if !near.is_empty() {
            blast_props(&mut world, &near);
            // The platforms the blasts let go swing down while the items fall (T09-145).
            for _ in 0..600 {
                let swung = world.swing_hanging(DT);
                physics.set_dynamic(world.colliders());
                world.step_items(&physics, DT);
                if !swung {
                    break;
                }
            }
            world.settle_items(&physics, 60.0);
        }
        let all: Vec<(ItemRuntime, ItemEffect)> = world
            .alive_items()
            .cloned()
            .zip(world.item_effects())
            .collect();
        for (item, effect) in all {
            // (A broken prop's death spawner may have made more; they are not counted.)
            let Some(was) = made.get(&item.entity) else {
                continue;
            };
            let origin = if placed.contains(&item.entity) {
                "placed"
            } else {
                "spawned"
            };
            let count = table.entry((origin, kind(effect))).or_default();
            count.items += 1;
            count.made += usize::from(
                standing_reach(&physics, was.position, was.model_transform, &was.hull)
                    .is_some_and(|r| r.0),
            );
            if (was.position - item.position).length() > 20.0 {
                fell.push(format!(
                    "{} {origin} {} {:.1?} -> {:.1?}",
                    info.id,
                    kind(effect),
                    was.position,
                    item.position
                ));
            }
            let at = item.position;
            let gravity = if item.no_gravity {
                "no gravity"
            } else {
                "gravity"
            };
            let place = format!(
                "{} {origin} {} made at {:.1?}, now {at:.1?}, {:?}",
                info.id,
                kind(effect),
                was.position,
                item.body.motion()
            );
            match standing_reach(&physics, at, item.model_transform, &item.hull) {
                Some((true, _)) => count.settled += 1,
                _ if reach_from_beside(&physics, at, item.model_transform, &item.hull) => {
                    count.settled += 1;
                    beside += 1;
                }
                Some((false, floor)) => {
                    let height = at.y - floor;
                    unreached.push(format!(
                        "{place}: {height:.2} m above its floor ({gravity})"
                    ));
                    // Anything within a standing player's reach of its floor must be taken.
                    if (-1.5..=2.0).contains(&height) {
                        wrong.push(unreached.last().unwrap().clone());
                    }
                }
                None => unreached.push(format!("{place}: no floor under it ({gravity})")),
            }
        }
    }
    println!("| items | kind | count | taken where made | taken at rest |\n|---|---|---|---|---|");
    let mut total = Count::default();
    for ((origin, kind), c) in &table {
        println!(
            "| {origin} | {kind} | {} | {} | {} |",
            c.items, c.made, c.settled
        );
        total.items += c.items;
        total.made += c.made;
        total.settled += c.settled;
    }
    println!(
        "| all | all | {} | {} | {} |",
        total.items, total.made, total.settled
    );
    println!(
        "\n{thrown} thrown by a launcher; {moving} still moving after 60 s; {beside} of the taken ones only from the ground beside them"
    );
    println!("\n{} moved more than 20 m:", fell.len());
    for f in &fell {
        println!("  {f}");
    }
    println!(
        "\n{} items a player standing under them does not reach:",
        unreached.len()
    );
    for u in &unreached {
        println!("  {u}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(moving, 0);
    let placed = table
        .iter()
        .filter(|((origin, _), _)| *origin == "placed")
        .fold((0, 0), |sum, (_, c)| (sum.0 + c.items, sum.1 + c.settled));
    assert_eq!(placed, (240, 238), "placed items, taken at rest");
    assert_eq!((total.items, total.settled), (1652, 1636));
    let mut left: BTreeMap<&str, usize> = BTreeMap::new();
    for u in &unreached {
        *left.entry(u.split(' ').next().unwrap()).or_default() += 1;
    }
    assert_eq!(left, BTreeMap::from(OUT_OF_REACH), "{unreached:#?}");
}

/// The items no standing player takes, by level.
const OUT_OF_REACH: [(&str, usize); 7] = [
    // A weapon without gravity, 3.1 m over the floor.
    ("1_2_approachingvillage", 1),
    // On what is left of a broken television, which cannot be hurt: 2.3 m over the floor, so a
    // hop takes it.
    ("1_6_inside_temple", 1),
    // No gravity, 5.3 m over the floor.
    ("3_3_chaolin_chambers", 10),
    // No gravity, 11.8 m over the floor.
    ("5_1_village", 1),
    // No collision under it: it keeps its place.
    ("5_6_skyislands", 1),
    // A spawner's weapon left on a moving thing, 2.9 m over the floor.
    ("6_1_compound", 1),
    // No gravity, over nothing.
    ("7_2_city_part_ii", 1),
];

/// The floors of the column through (`x`, `z`) between `top` and `bottom`, from the top down.
fn floors_in_column(physics: &QueryWorld, x: f32, z: f32, top: f32, bottom: f32) -> Vec<f32> {
    let mut out = Vec::new();
    let mut from = top;
    while out.len() < 8 && from > bottom {
        let Some(y) = floor_below(physics, Vec3::new(x, from, z), from - bottom) else {
            break;
        };
        out.push(y);
        from = y - 0.1;
    }
    out
}

fn floor_below(physics: &QueryWorld, from: Vec3, reach: f32) -> Option<f32> {
    let ray = Ray::new(from, Vec3::NEG_Y)?;
    let statics = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    physics.raycast(&ray, reach, &statics).map(|h| h.point.y)
}

/// Every detector area of the campaign: can a player standing on some floor under or in it enter
/// it, tested by its feet as one point (as the game did) and by its hull (as the original does)?
#[test]
fn the_detector_areas_of_the_campaign_are_entered_by_the_player_s_hull() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let (mut areas, mut by_point, mut by_hull) = (0usize, 0usize, 0usize);
    let mut gained = Vec::new();
    for info in levels.iter().filter(|l| l.group != "multiplayer") {
        let scene = load_level(&vfs, &info.wld, &options, &mut |_| {}).unwrap();
        let physics = build_static(&scene).unwrap();
        let bytes = vfs.read(&info.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        for (id, area) in world.trigger_areas() {
            if area.target == Some(id) {
                continue; // a door's own proximity stand-in
            }
            areas += 1;
            let r = area.radius;
            let step = (r / 8.0).max(0.25);
            let n = (r / step).ceil() as i32;
            let (mut point, mut hull) = (false, false);
            'columns: for i in -n..=n {
                for k in -n..=n {
                    let x = area.position.x + i as f32 * step;
                    let z = area.position.z + k as f32 * step;
                    let top = area.position.y + r + 0.5;
                    for floor in floors_in_column(&physics, x, z, top, area.position.y - r - 3.0) {
                        let feet = Vec3::new(x, floor, z);
                        let touched =
                            area.touches(&Toucher::player(id, &PlayerHull::standing(feet)));
                        if area.contains(feet) {
                            point = true;
                            assert!(touched, "the feet are part of the hull: {area:?} {feet}");
                        }
                        hull |= touched;
                        if point && hull {
                            break 'columns;
                        }
                    }
                }
            }
            by_point += usize::from(point);
            by_hull += usize::from(hull);
            if hull && !point {
                gained.push(format!(
                    "{} {} at {:.1?}",
                    info.id,
                    world.entity_name(id).unwrap_or("?"),
                    area.position
                ));
            }
        }
    }
    println!(
        "{areas} detector areas; a walking player can enter {by_point} with its feet point, {by_hull} with its hull; only with the hull:"
    );
    for g in &gained {
        println!("  {g}");
    }
    assert!(by_hull >= by_point);
}

/// The primitive hulls of the mechanism template `name` of a model or mechanism file: for each,
/// its offset, its kind and its first two sizes.
fn template_hulls(
    vfs: &(dyn Vfs + Send + Sync),
    path: &str,
    name: &str,
) -> Vec<([f32; 3], i64, f32, f32)> {
    let read = |path: &str| vfs.read(&VfsPath::new(path).unwrap()).unwrap();
    let mut bytes = read(path);
    let external = Container::parse(&bytes).ok().and_then(|c| {
        c.external_objects
            .iter()
            .find(|e| c.external_type_name(e.type_id) == Some("CMechanismTemplateHolder"))
            .map(|e| c.files[e.file_ref as usize].path.to_string())
    });
    if let Some(external) = external {
        bytes = read(&external);
    }
    let container = Container::parse(&bytes).unwrap();
    let decoded = container.decode_objects().unwrap();
    let mut out = Vec::new();
    for object in &decoded.objects {
        if decoded.types.type_name(object.type_id) != Some("CMechanismTemplate") {
            continue;
        }
        let Value::Struct(template) = &object.value else {
            continue;
        };
        let own = match template.values.first() {
            Some(Value::Ident(i)) => container.ident(*i),
            _ => None,
        };
        if own != Some(name) {
            continue;
        }
        let part = template.values[2].as_struct().unwrap();
        let Value::List(hulls) = &part.values[4] else {
            panic!("{path}: no hull list")
        };
        for entry in hulls {
            // The hull reference is the entry's last but one member in both versions of the type.
            let values = &entry.as_struct().unwrap().values;
            let id = values[values.len() - 2].as_ref_id().unwrap();
            let Value::Struct(hull) = &decoded.object(id).unwrap().value else {
                panic!("{path}: not a hull")
            };
            let offset = hull.values[0].as_struct().unwrap().values[1]
                .as_struct()
                .unwrap();
            let offset: Vec<f32> = offset
                .values
                .iter()
                .map(|v| v.as_f64().unwrap() as f32)
                .collect();
            let desc = &hull.values[2].as_struct().unwrap().values;
            let kind = match &desc[0] {
                Value::Enum { value, .. } => i64::from(*value),
                other => other.as_i64().unwrap(),
            };
            out.push((
                [offset[0], offset[1], offset[2]],
                kind,
                desc[1].as_f64().unwrap() as f32,
                desc[2].as_f64().unwrap() as f32,
            ));
        }
    }
    out
}

fn item_models(vfs: &(dyn Vfs + Send + Sync), dir: &str, out: &mut Vec<String>) {
    for entry in vfs.list(&VfsPath::new(dir).unwrap()).unwrap() {
        let path = format!("{dir}/{}", entry.name);
        if entry.name.to_ascii_lowercase().ends_with("_item.mdl") {
            out.push(path);
        } else if !entry.name.contains('.') {
            item_models(vfs, &path, out);
        }
    }
}

/// The sizes the code states are the data's: every item model's hull, and the player's.
#[test]
fn the_item_and_player_hulls_are_the_data_s() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut models = Vec::new();
    for dir in ["Items", "Weapons"] {
        item_models(
            &vfs,
            &format!("Content/SeriousSam2/Models/{dir}"),
            &mut models,
        );
    }
    assert!(models.len() >= 20, "{models:?}");
    let mut others = Vec::new();
    for model in &models {
        let hulls = template_hulls(&vfs, model, "Default");
        let standard = matches!(
            hulls[..],
            [(offset, 0, across, _)]
                if offset == [0.0, STANDARD_ITEM_HULL.top * 0.5, 0.0]
                    && across == STANDARD_ITEM_HULL.radius * 2.0
        );
        if !standard {
            others.push(model.rsplit('/').next().unwrap().to_ascii_lowercase());
        }
    }
    others.sort();
    println!(
        "{} item and weapon pickup models; all but {others:?} have the standard hull",
        models.len()
    );
    // None of these is picked up in this game yet: the flamer and napalm pickups (boxes; no
    // world places them) and the vehicles' repair item (a ball 4 m across).
    assert_eq!(
        others,
        ["flamer_item.mdl", "napalm_item.mdl", "repair_item.mdl"]
    );
    // A story item's model may have another: a key's is a capsule 1 m across and 2 m long.
    let key = "Content/SeriousSam2/Models/Levels/01_Mdigbo/Objects/Key_01/Key_Item.mdl";
    let bytes = vfs.read(&VfsPath::new(key).unwrap()).unwrap();
    let hull = Hull::from_model(&bytes, &|f| vfs.read(&VfsPath::new(f).ok()?).ok()).unwrap();
    assert!(
        (hull.radius - 0.5).abs() < 0.1 && (hull.top - hull.bottom - 2.0).abs() < 0.01,
        "{hull:?}"
    );
    let player = "Content/SeriousSam2/Models/Player/SeriousSam/SeriousSam.mdl";
    for (template, height) in [
        ("Default", PLAYER_HULL_HEIGHT),
        ("Crouch", PLAYER_HULL_CROUCH_HEIGHT),
    ] {
        let hulls = template_hulls(&vfs, player, template);
        let (offset, kind, across, long) = hulls[0];
        assert_eq!(hulls.len(), 1, "{template}");
        assert_eq!(kind, 2, "a capsule");
        assert!(
            (offset[1] - height * 0.5).abs() < 1e-5,
            "{template}: {offset:?}"
        );
        assert!(
            (across - PLAYER_HULL_RADIUS * 2.0).abs() < 1e-5,
            "{template}"
        );
        assert!((long - height).abs() < 1e-5, "{template}: {long}");
    }
}
