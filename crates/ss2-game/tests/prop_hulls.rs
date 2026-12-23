//! Data-gated (skips without `SS2_DATA_DIR`): the props of the retail worlds collide with the
//! hulls of their models' mechanisms (T09-145). The hulls computed from the templates are checked
//! against the mechanisms the worlds store, and the report says how far the boxes the props had
//! before (the box of the model configuration) were from them.

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_game::entities::{GameplayWorld, PropRuntime};
use ss2_game::player_hull::{PLAYER_HULL_HEIGHT, PLAYER_HULL_RADIUS};
use ss2_game::prop_hulls::{HullKind, PlacedHull, bounds_of};
use ss2_meta::{Container, Decoded, Struct, Value};
use ss2_physics::geometry::{Aabb, Ray};
use ss2_physics::query::{
    ColliderId, DynamicCollider, PhysMaterialId, QueryFilter, QueryWorld, Shape, SpatialQuery,
};
use ss2_physics::spatial::Layers;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

fn member<'v>(d: &Decoded, s: &'v Struct, owner: &str, name: &str) -> Option<&'v Value> {
    d.types.member(s, owner, name)
}

fn floats(v: &Value) -> Vec<f32> {
    match v {
        Value::Struct(s) => s.values.iter().flat_map(floats).collect(),
        other => other.as_f64().map(|f| f as f32).into_iter().collect(),
    }
}

/// A primitive hull as a world stores it: its type (0 to 3), its three sizes, its centre and its
/// own Y axis.
#[derive(Clone, Copy, Debug)]
struct Stored {
    kind: i64,
    sizes: [f32; 3],
    position: Vec3,
    up: Vec3,
    body: bool,
}

/// The primitive hulls of every stored mechanism of the entities of class `class`, by the serial of
/// the entity (a prop's) or by its object id (a door's).
fn stored_hulls(bytes: &[u8], class: &str) -> BTreeMap<u32, Vec<Stored>> {
    let container = Container::parse(bytes).unwrap();
    let d = container.decode_objects().unwrap();
    let object = |v: Option<&Value>| v.and_then(Value::as_ref_id).and_then(|id| d.object(id));
    let hull = |id: u32, body: bool| -> Option<Stored> {
        let o = d.object(id)?;
        if d.types.type_name(o.type_id) != Some("CPrimitiveHull") {
            return None;
        }
        let s = o.value.as_struct()?;
        let at = floats(member(&d, s, "CAspect", "7")?);
        let desc = member(&d, s, "CPrimitiveHull", "1")?.as_struct()?;
        let kind = desc.values.first()?.as_i64()?;
        let size = |i: usize| desc.values[i].as_f64().unwrap_or(0.0) as f32;
        let q = Quat::from_xyzw(at[0], at[1], at[2], at[3]).normalize();
        Some(Stored {
            kind,
            sizes: [size(1), size(2), size(3)],
            position: Vec3::new(at[4], at[5], at[6]),
            up: q * Vec3::Y,
            body,
        })
    };
    // The hulls each body carries.
    let mut carried: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for o in &d.objects {
        if d.types.type_name(o.type_id) == Some("CPrimitiveHull")
            && let Some(body) = o
                .value
                .as_struct()
                .and_then(|s| member(&d, s, "CHull", "1"))
                .and_then(Value::as_ref_id)
        {
            carried.entry(body).or_default().push(o.id);
        }
    }
    let mut out = BTreeMap::new();
    for o in &d.objects {
        if d.types.type_name(o.type_id) != Some(class) {
            continue;
        }
        let Some(s) = o.value.as_struct() else {
            continue;
        };
        let serial = if class == "SDoorEntity" {
            Some(i64::from(o.id))
        } else {
            member(&d, s, "CEntity", "1").and_then(Value::as_i64)
        };
        let mechanism = object(member(&d, s, class, "5")).and_then(|m| m.value.as_struct());
        let (Some(serial), Some(mechanism)) = (serial, mechanism) else {
            continue;
        };
        let Some(Value::List(parts)) = member(&d, mechanism, "CMechanism", "1") else {
            continue;
        };
        let mut hulls = Vec::new();
        for part in parts.iter().filter_map(Value::as_struct) {
            if let Some(id) = member(&d, part, "CMechanismPart", "5").and_then(Value::as_ref_id) {
                hulls.extend(hull(id, false));
            }
            if let Some(body) = member(&d, part, "CMechanismPart", "3").and_then(Value::as_ref_id) {
                for &id in carried.get(&body).into_iter().flatten() {
                    hulls.extend(hull(id, true));
                }
            }
        }
        out.insert(serial as u32, hulls);
    }
    out
}

/// The object ids of the doors a world stores with a detection hull (`en_phuDetectionArea`).
fn doors_with_a_detection_hull(bytes: &[u8]) -> Vec<u32> {
    let container = Container::parse(bytes).unwrap();
    let d = container.decode_objects().unwrap();
    d.objects
        .iter()
        .filter(|o| d.types.type_name(o.type_id) == Some("SDoorEntity"))
        .filter(|o| {
            o.value
                .as_struct()
                .and_then(|s| member(&d, s, "SDoorEntity", "7"))
                .and_then(Value::as_ref_id)
                .is_some_and(|id| d.object(id).is_some())
        })
        .map(|o| o.id)
        .collect()
}

/// Whether the player can stand somewhere within the door's touch (a sphere of 1.6 m about its
/// origin, met by the player's hull) without being inside one of its hulls.
fn can_be_walked_up_to(origin: Vec3, hulls: &[PlacedHull]) -> bool {
    let world = world_of(hulls);
    let (radius, height) = (PLAYER_HULL_RADIUS, PLAYER_HULL_HEIGHT);
    let player = Shape::Capsule {
        half_height: height * 0.5 - radius,
        radius,
    };
    let reach = 1.6 + radius - 0.05;
    let mut found = Vec::new();
    (-20..=20).any(|x| {
        (-20..=20).any(|z| {
            let at = Vec3::new(x as f32, 0.0, z as f32) * (reach / 20.0);
            if at.length() > reach {
                return false;
            }
            found.clear();
            let feet = origin + at + Vec3::Y * 0.05;
            world
                .overlap(
                    &player,
                    feet + Vec3::Y * (height * 0.5),
                    &QueryFilter::default(),
                    &mut found,
                )
                .unwrap();
            found.is_empty()
        })
    })
}

/// Whether the computed hull is the stored one: the same kind and sizes, the same place and,
/// for what is not a ball, the same axis (either way round), each within `slack` metres.
fn same(computed: &PlacedHull, stored: &Stored, slack: f32) -> bool {
    let (kind, sizes) = match computed.kind {
        HullKind::Sphere { radius } => (0, vec![radius * 2.0]),
        HullKind::Box { half } => (1, (half * 2.0).to_array().to_vec()),
        HullKind::Capsule {
            half_length,
            radius,
        } => (2, vec![radius * 2.0, half_length * 2.0]),
        HullKind::Cylinder {
            half_length,
            radius,
        } => (3, vec![radius * 2.0, half_length * 2.0]),
    };
    let up = computed.rotation * Vec3::Y;
    kind == stored.kind
        && sizes
            .iter()
            .zip(stored.sizes)
            .all(|(a, b)| (a - b).abs() <= slack.max(0.02 * a))
        && (computed.position - stored.position).length() <= slack
        && (kind == 0 || up.dot(stored.up).abs() > 0.99)
        && computed.body == stored.body
}

fn old_box(vfs: &dyn Vfs, prop: &PropRuntime) -> Option<Aabb> {
    let data = ss2_game::props::read_path(vfs, prop.model_path.as_deref()?)?;
    let m = Mat4::from_scale_rotation_translation(
        Vec3::splat(prop.stretch),
        prop.rotation,
        prop.position,
    );
    let corners = Aabb::new(data.min, data.max).corners();
    let first = m.transform_point3(corners[0]);
    Some(
        corners
            .iter()
            .map(|&c| m.transform_point3(c))
            .fold(Aabb::new(first, first), |b, p| b.union(&Aabb::new(p, p))),
    )
}

fn world_of(hulls: &[PlacedHull]) -> QueryWorld {
    let mut w = QueryWorld::new();
    w.set_dynamic(
        hulls
            .iter()
            .map(|h| DynamicCollider {
                id: ColliderId(1),
                layers: Layers::BODY,
                shape: h.shape(),
                position: h.position,
                material: PhysMaterialId::default(),
            })
            .collect(),
    );
    w
}

/// Of rays that meet the old box, aimed level at random points of it from all round: how many
/// meet none of the hulls.
fn shots_beside(old: &Aabb, hulls: &[PlacedHull], seed: &mut u64) -> (usize, usize) {
    let mut next = || {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 33) as f32 / (1_u64 << 31) as f32
    };
    let world = world_of(hulls);
    let half = old.half_extents();
    let (mut met, mut beside) = (0, 0);
    for _ in 0..100 {
        let target = old.min + (old.max - old.min) * Vec3::new(next(), next(), next());
        let angle = next() * std::f32::consts::TAU;
        let from = old.center()
            + Vec3::new(angle.cos(), next() - 0.3, angle.sin()) * (half.length() * 3.0 + 3.0);
        let Some(ray) = Ray::new(from, target - from) else {
            continue;
        };
        if old.raycast(&ray, 1_000.0).is_none() {
            continue;
        }
        met += 1;
        beside += usize::from(
            world
                .raycast(&ray, 1_000.0, &QueryFilter::default())
                .is_none(),
        );
    }
    (met, beside)
}

#[test]
fn the_retail_props_collide_with_their_mechanisms_hulls() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let (mut live, mut resolved, mut worlds) = (0, 0, 0);
    let mut missing: BTreeMap<String, usize> = BTreeMap::new();
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut stored_total, mut matched, mut props_all, mut turned) = (0, 0, 0, 0);
    let mut unmatched: BTreeMap<String, usize> = BTreeMap::new();
    let mut beyond = [0_usize; 5];
    let (mut fixed, mut fixed_props) = (0, 0);
    let mut larger = 0;
    let (mut rays, mut beside) = (0, 0);
    let mut ratios = Vec::new();
    // By model: the furthest the old box reached beyond the hulls, and how many props of it.
    let mut worst: BTreeMap<String, (f32, usize)> = BTreeMap::new();
    let (mut hanging, mut sticks) = (Vec::new(), 0);
    let mut seed = 5_u64;
    for info in &levels {
        let bytes = vfs.read(&info.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        if world.prop_count() == 0 {
            continue;
        }
        worlds += 1;
        world.resolve_enemy_attacks(&vfs, &ss2_game::ai::AiProfile::default());
        let stored = stored_hulls(&bytes, "SPropEntity");
        for prop in world.alive_props() {
            live += 1;
            let name = prop.model_path.clone().unwrap_or_default();
            let short = name.rsplit('/').take(2).collect::<Vec<_>>().join(" in ");
            match world.prop_mechanism(prop.entity) {
                None => *missing.entry("no model file named".into()).or_default() += 1,
                Some(Err(why)) => *missing.entry(format!("{why:?}: {name}")).or_default() += 1,
                Some(Ok(_)) => resolved += 1,
            }
            if prop.swing().is_some() {
                hanging.push(format!("{} {:.1}", info.id, prop.position));
            }
            sticks += usize::from(prop.braces().is_some());
            fixed_props += usize::from(prop.hulls().iter().any(|h| !h.body));
            for h in prop.hulls() {
                fixed += usize::from(!h.body);
                let kind = match h.kind {
                    HullKind::Sphere { .. } => "sphere",
                    HullKind::Box { .. } => "box",
                    HullKind::Capsule { .. } => "capsule",
                    HullKind::Cylinder { .. } => "cylinder",
                };
                *kinds.entry(kind).or_default() += 1;
                turned += usize::from(matches!(
                    h.shape(),
                    Shape::TurnedBox { .. } | Shape::TurnedCapsule { .. }
                ));
            }
            // Against the mechanism the world stores.
            if let Some(list) = stored.get(&prop.serial) {
                let mut all = !list.is_empty();
                for s in list {
                    stored_total += 1;
                    if prop.hulls().iter().any(|h| same(h, s, 0.05)) {
                        matched += 1;
                    } else {
                        all = false;
                        *unmatched.entry(short.clone()).or_default() += 1;
                    }
                }
                props_all += usize::from(all);
            }
            // Against the box it had before.
            let (Some(old), Some(new)) = (old_box(&vfs, prop), bounds_of(prop.hulls())) else {
                continue;
            };
            let excess = (new.min - old.min).max(old.max - new.max).max_element();
            for (slot, limit) in [0.1, 0.5, 1.0, 3.0, 6.0].into_iter().enumerate() {
                beyond[slot] += usize::from(excess > limit);
            }
            larger += usize::from((old.min - new.min).max(new.max - old.max).max_element() > 0.25);
            let volume = |b: &Aabb| {
                let s = b.max - b.min;
                s.x * s.y * s.z
            };
            ratios.push(volume(&old) / volume(&new).max(1e-4));
            let entry = worst.entry(short.clone()).or_default();
            entry.0 = entry.0.max(excess);
            entry.1 += 1;
            let (met, free) = shots_beside(&old, prop.hulls(), &mut seed);
            rays += met;
            beside += free;
        }
    }
    ratios.sort_by(f32::total_cmp);
    let mut worst: Vec<(String, (f32, usize))> = worst.into_iter().collect();
    worst.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    let at = |q: f32| ratios[((ratios.len() - 1) as f32 * q) as usize];
    println!("{live} live props in {worlds} worlds; {resolved} take the hulls of their mechanism");
    println!("hulls by kind {kinds:?}, {turned} boxes and capsules turned off the world's axes");
    println!("{fixed} hulls of {fixed_props} props are fixed parts, which stop the walking player");
    println!("without: {missing:#?}");
    println!(
        "stored mechanisms: {matched} of {stored_total} primitive hulls are computed within 5 cm; \
         {props_all} props with all of theirs"
    );
    println!("not matched, by model: {unmatched:?}");
    println!(
        "old box beyond the hulls' bounds by more than 0.1/0.5/1/3/6 m: {beyond:?}; hulls beyond \
         the old box by more than 0.25 m: {larger}"
    );
    println!(
        "old box volume over the volume of the box round the hulls: median {:.2}, 90 % {:.2}, \
         99 % {:.2}",
        at(0.5),
        at(0.9),
        at(0.99)
    );
    println!("of {rays} shots at the old boxes, {beside} pass beside the hulls");
    println!("furthest by model (metres beyond the hulls, props):");
    for (model, (excess, count)) in worst.iter().take(14) {
        println!("  {excess:.2} m, {count}: {model}");
    }
    println!("hanging platforms: {hanging:#?}; sticks {sticks}");
    assert!(live > 1_600, "{live}");
    // Every live prop, the ones whose model the world itself stores included (T09-154).
    assert_eq!(resolved, live, "{missing:#?}");
    // All but the carrots, which the worlds store with a body their template does not have: the
    // original remakes a mechanism from the template when the level starts.
    assert!(
        unmatched.keys().all(|model| model.starts_with("Carrot")),
        "{unmatched:?}"
    );
    assert!(
        matched * 1000 >= stored_total * 995,
        "{matched} of {stored_total}"
    );
    // The six with a hinge: the three motors of `2_3_branchester` drive theirs (T09-529).
    assert_eq!(hanging.len(), 6, "{hanging:#?}");
    assert_eq!(sticks, 3);
}

#[test]
fn the_retail_doors_collide_with_their_mechanisms_hulls() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let (mut doors, mut resolved, mut stored_total, mut matched) = (0, 0, 0, 0);
    let mut without = Vec::new();
    let (mut touched, mut out_of_reach) = (0, Vec::new());
    let mut unmatched: BTreeMap<String, usize> = BTreeMap::new();
    for info in &discover_levels(&vfs).unwrap() {
        println!("{}", info.id);
        let bytes = vfs.read(&info.wld).unwrap();
        let mut world = GameplayWorld::new();
        let report = world.spawn_level(&bytes).unwrap();
        if world.door_count() == 0 {
            continue;
        }
        world.resolve_doors(&vfs);
        let stored = stored_hulls(&bytes, "SDoorEntity");
        let detecting = doors_with_a_detection_hull(&bytes);
        for &(object, id) in &report.entities {
            let Some(id) = id.filter(|&id| world.door(id).is_some()) else {
                continue;
            };
            doors += 1;
            let model = world
                .door_placement(id)
                .and_then(|p| p.model_path.clone())
                .unwrap_or_default();
            let hulls = world.door_hulls(id);
            if hulls.is_empty() {
                without.push(format!("{} {object} {model}", info.id));
                continue;
            }
            resolved += 1;
            if detecting.contains(&object) {
                touched += 1;
                let origin = world.door_placement(id).unwrap().position;
                if !can_be_walked_up_to(origin, hulls) {
                    out_of_reach.push(format!("{} {object} {model}", info.id));
                }
            }
            for s in stored.get(&object).into_iter().flatten() {
                stored_total += 1;
                if hulls.iter().any(|h| same(h, s, 0.05)) {
                    matched += 1;
                } else {
                    *unmatched
                        .entry(format!("{} {object} {model}", info.id))
                        .or_default() += 1;
                }
            }
        }
    }
    println!("{resolved} of {doors} doors take the hulls of their mechanism");
    println!("without: {without:#?}");
    println!("stored mechanisms: {matched} of {stored_total} primitive hulls within 5 cm");
    println!("not matched: {unmatched:#?}");
    println!("of {touched} doors a touch opens, out of reach: {out_of_reach:#?}");
    assert!(out_of_reach.is_empty());
    assert!(doors > 150, "{doors}");
    assert!(resolved * 100 >= doors * 95, "{resolved} of {doors}");
    assert!(
        matched * 100 >= stored_total * 90,
        "{matched} of {stored_total}"
    );
}
