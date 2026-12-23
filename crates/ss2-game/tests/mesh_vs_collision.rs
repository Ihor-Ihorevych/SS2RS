//! Data-gated (skips without `SS2_DATA_DIR`): why the authored navigation meshes cross the level's
//! static collision (roadmap T09-135).
//!
//! The finding, and what this test keeps true:
//!
//! 1. every hull of a static model entity is on the category `solid` (the game's category table,
//!    `docs/re/wld-physics.md`, makes a character hull collide with `solid` and the mesh baker's
//!    rays hit it too), so the static collision the loader builds is the model hulls as they are
//!    and there is nothing in it that the original's characters pass through;
//! 2. the mesh nevertheless has links whose centre a wall, a fence, a trunk or a rock stands at: a
//!    thin horizontal ray through the link's 2 m crossing is blocked at about 16% of the links, and
//!    the links blocked from the ground to well above a head end almost always in a stub of one or
//!    two square metres (the raster's smallest cells, which the baker keeps up to a wall).
//!
//! The cheaper of two probes is used (every 8th link, rays at 0.3 m steps); run with `--nocapture`
//! for the numbers.

use std::collections::BTreeMap;

use ss2_core::math::Vec3;
use ss2_meta::{Container, Value};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_vfs::Vfs;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};
use ss2_world::nav::NavGraph;

/// `(entity class, hull class, category)` of every hull of a world that belongs to an entity, with
/// the count.
fn hulls_by_owner(bytes: &[u8]) -> BTreeMap<(String, String, String), usize> {
    let mut out = BTreeMap::new();
    let Ok(container) = Container::parse(bytes) else {
        return out;
    };
    let Ok(decoded) = container.decode_objects() else {
        return out;
    };
    for object in &decoded.objects {
        let Some(class) = decoded.types.type_name(object.type_id) else {
            continue;
        };
        if !matches!(
            class,
            "CModelHull" | "CPrimitiveHull" | "CDummyHull" | "CFluidHull" | "CForceFieldHull"
        ) {
            continue;
        }
        let Value::Struct(hull) = &object.value else {
            continue;
        };
        let category = match decoded.types.member(hull, "CHull", "2") {
            Some(Value::Ident(i)) => container.ident(*i).unwrap_or("?").to_string(),
            _ => "?".to_string(),
        };
        let owner = (|| {
            let mechanism =
                decoded.object(decoded.types.member(hull, "CHull", "9")?.as_ref_id()?)?;
            let Value::Struct(mechanism) = &mechanism.value else {
                return None;
            };
            let renderable = decoded.object(
                decoded
                    .types
                    .member(mechanism, "CMechanism", "6")?
                    .as_ref_id()?,
            )?;
            let Value::Struct(renderable) = &renderable.value else {
                return None;
            };
            let entity = decoded.object(
                decoded
                    .types
                    .member(renderable, "CAspect", "5")?
                    .as_ref_id()?,
            )?;
            decoded.types.type_name(entity.type_id).map(str::to_string)
        })()
        .unwrap_or_else(|| "?".to_string());
        *out.entry((owner, class.to_string(), category)).or_default() += 1;
    }
    out
}

#[test]
fn every_static_model_hull_is_solid() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let mut total: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        for (key, n) in hulls_by_owner(&bytes) {
            *total.entry(key).or_default() += n;
        }
    }
    let static_models: usize = total
        .iter()
        .filter(|((owner, ..), _)| owner == "CStaticModelEntity")
        .map(|(_, n)| n)
        .sum();
    let not_solid: Vec<_> = total
        .iter()
        .filter(|((owner, _, category), _)| owner == "CStaticModelEntity" && category != "solid")
        .collect();
    eprintln!("{static_models} hulls of static model entities; not solid: {not_solid:?}");
    assert!(static_models > 20_000, "{static_models}");
    assert!(not_solid.is_empty(), "{not_solid:?}");
    // The doors' hulls are solid too (the game's category table: a character hull collides with
    // `solid`, so a closed door stops a puppet).
    assert!(
        total
            .iter()
            .filter(|((owner, ..), _)| owner == "SDoorEntity")
            .all(|((_, _, category), _)| category == "solid")
    );
}

#[test]
fn the_meshs_links_cross_walls_mostly_in_stubs() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let filter = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let heights: Vec<f32> = (0..14).map(|i| 0.05 + i as f32 * 0.3).collect();
    let (mut sampled, mut blocked_low) = (0_usize, 0_usize);
    // [plain nodes, stubs of up to 2 m2] x [sampled links, blocked at every height]
    let mut full = [[0_usize; 2]; 2];
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(Some(graph)) = NavGraph::from_wld_bytes(&bytes) else {
            continue;
        };
        let options = LoadOptions {
            max_texture_size: 4,
            ..LoadOptions::default()
        };
        let Ok(scene) = load_level(&vfs, &level.wld, &options, &mut |_| {}) else {
            continue;
        };
        let Ok(physics) = build_static(&scene) else {
            continue;
        };
        let mut n = 0_usize;
        for node in &graph.mesh().nodes {
            for link in &node.links {
                n += 1;
                if !n.is_multiple_of(8) {
                    continue;
                }
                let target = &graph.mesh().nodes[link.target as usize];
                let area = |w: u16, d: u16| i32::from(w) * i32::from(d);
                let stub = usize::from(
                    area(node.width, node.depth) <= 2 || area(target.width, target.depth) <= 2,
                );
                let direction = match format!("{:?}", link.direction).as_str() {
                    "PlusZ" => Vec3::Z,
                    "PlusX" => Vec3::X,
                    "MinusZ" => Vec3::NEG_Z,
                    _ => Vec3::NEG_X,
                };
                sampled += 1;
                full[stub][0] += 1;
                let hit_at = |h: f32| {
                    Ray::new(link.point - direction + Vec3::Y * h, direction)
                        .and_then(|ray| physics.raycast(&ray, 2.0, &filter))
                        .is_some_and(|hit| hit.normal.y.abs() < 0.7)
                };
                blocked_low += usize::from(hit_at(0.05));
                if heights.iter().all(|&h| hit_at(h)) {
                    full[stub][1] += 1;
                }
            }
        }
    }
    let low = blocked_low as f64 / sampled as f64;
    let stubs_of_full = full[1][1] as f64 / (full[0][1] + full[1][1]).max(1) as f64;
    eprintln!(
        "{sampled} links sampled: {:.1}% blocked by a ray 5 cm over the link; blocked from 5 cm to 4 m: {} of {} plain links, {} of {} links with a stub end ({:.0}% of them in stubs)",
        100.0 * low,
        full[0][1],
        full[0][0],
        full[1][1],
        full[1][0],
        100.0 * stubs_of_full
    );
    assert!(sampled > 30_000, "{sampled}");
    assert!(
        (0.04..0.30).contains(&low),
        "the mesh crosses the level's collision at {:.1}% of its links",
        100.0 * low
    );
    assert!(
        stubs_of_full > 0.7,
        "the walls the links cross from the ground up end in stubs: {:.0}%",
        100.0 * stubs_of_full
    );
}
