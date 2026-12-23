use ss2_physics::geometry::Ray;
use ss2_physics::query::{
    ColliderId, DynamicCollider, PhysMaterialId, QueryFilter, QueryWorld, SpatialQuery,
};
use ss2_physics::spatial::Layers;

use super::*;

fn hull(kind: HullKind, position: Vec3, rotation: Quat) -> TemplateHull {
    TemplateHull {
        kind,
        position,
        rotation,
        part: "Main".to_string(),
        body: true,
        hinged: false,
    }
}

fn plank() -> TemplateHull {
    hull(
        HullKind::Box {
            half: Vec3::new(1.0, 0.1, 0.25),
        },
        Vec3::new(1.0, 0.5, 0.0),
        Quat::IDENTITY,
    )
}

fn world(hulls: &[PlacedHull]) -> QueryWorld {
    let mut w = QueryWorld::new();
    w.set_dynamic(
        hulls
            .iter()
            .map(|h| DynamicCollider {
                id: ColliderId(7),
                layers: Layers::BODY,
                shape: h.shape(),
                position: h.position,
                material: PhysMaterialId::default(),
            })
            .collect(),
    );
    w
}

fn shot_down(world: &QueryWorld, x: f32, z: f32) -> bool {
    let ray = Ray::new(Vec3::new(x, 10.0, z), Vec3::NEG_Y).unwrap();
    world.raycast(&ray, 30.0, &QueryFilter::default()).is_some()
}

#[test]
fn a_hull_is_placed_and_stretched_with_its_prop() {
    // Stretch 2, a quarter turn about Y: the offset turns and doubles, the sizes double, and the
    // footprint swaps.
    let placed = plank().place(
        Vec3::new(10.0, 0.0, 0.0),
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        2.0,
    );
    assert!((placed.position - Vec3::new(10.0, 1.0, -2.0)).length() < 1e-5);
    assert_eq!(
        placed.kind,
        HullKind::Box {
            half: Vec3::new(2.0, 0.2, 0.5)
        }
    );
    let Shape::Box { half_extents } = placed.shape() else {
        panic!(
            "a quarter turn keeps the box on the axes: {:?}",
            placed.shape()
        );
    };
    assert!((half_extents - Vec3::new(0.5, 0.2, 2.0)).length() < 1e-4);
    let bounds = placed.bounds();
    assert!((bounds.half_extents() - half_extents).length() < 1e-4);
}

#[test]
fn a_shot_beside_a_turned_hull_passes_and_a_shot_into_it_hits() {
    let placed = plank().place(
        Vec3::ZERO,
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
        1.0,
    );
    assert!(matches!(placed.shape(), Shape::TurnedBox { .. }));
    let w = world(&[placed]);
    let centre = placed.position;
    assert!(shot_down(&w, centre.x, centre.z));
    assert!(shot_down(&w, centre.x + 0.6, centre.z - 0.6), "along it");
    // Inside the box around the turned plank, but beside the plank.
    assert!(placed.bounds().half_extents().x > 0.8);
    assert!(!shot_down(&w, centre.x + 0.6, centre.z + 0.6));
}

#[test]
fn round_hulls_become_upright_or_turned_shapes() {
    let capsule = hull(
        HullKind::Capsule {
            half_length: 2.0,
            radius: 0.2,
        },
        Vec3::ZERO,
        Quat::IDENTITY,
    );
    let upright = capsule.place(Vec3::ZERO, Quat::from_rotation_y(1.0), 1.5);
    let Shape::Capsule {
        half_height,
        radius,
    } = upright.shape()
    else {
        panic!("{:?}", upright.shape());
    };
    assert!((half_height - 2.7).abs() < 1e-5 && (radius - 0.3).abs() < 1e-5);
    let leaning = capsule.place(Vec3::ZERO, Quat::from_rotation_z(0.8), 1.0);
    assert!(matches!(leaning.shape(), Shape::TurnedCapsule { .. }));
    let drum = hull(
        HullKind::Cylinder {
            half_length: 1.0,
            radius: 0.5,
        },
        Vec3::Y,
        Quat::IDENTITY,
    )
    .place(Vec3::ZERO, Quat::IDENTITY, 1.0);
    assert!(matches!(drum.shape(), Shape::Cylinder { .. }));
    let w = world(&[drum]);
    assert!(shot_down(&w, 0.3, 0.3));
    assert!(!shot_down(&w, 0.4, 0.4), "past its round side");
    assert!((drum.distance(Vec3::new(2.0, 1.0, 0.0)) - 1.5).abs() < 1e-5);
    assert!(drum.distance(Vec3::Y) < 0.0);
}

#[test]
fn a_hull_moved_about_a_point_keeps_its_distance_from_it() {
    let placed = plank().place(Vec3::ZERO, Quat::IDENTITY, 1.0);
    let moved = placed.moved(
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
        Vec3::new(0.0, 0.5, 0.0),
        Vec3::X,
    );
    assert!((moved.position - Vec3::new(1.0, 1.5, 0.0)).length() < 1e-5);
    assert!(moved.bounds().half_extents().y > 0.99);
}

#[test]
fn the_box_round_several_hulls_holds_them_all() {
    let a = plank().place(Vec3::ZERO, Quat::IDENTITY, 1.0);
    let b = plank().place(Vec3::new(0.0, 5.0, 0.0), Quat::IDENTITY, 1.0);
    let all = bounds_of(&[a, b]).unwrap();
    assert!((all.min.y - 0.4).abs() < 1e-5 && (all.max.y - 5.6).abs() < 1e-5);
    assert!(bounds_of(&[]).is_none());
}

#[test]
fn a_hull_takes_its_shapes_material_then_its_parts_then_the_templates() {
    let file = |s: &str| Some(HullMaterial::File(s.to_string()));
    let own = Some(HullMaterial::Own(Surface::LEGGED_BODY));
    let template = file("template.mat");
    let template = template.as_ref();
    assert_eq!(
        hull_material(file("shape.mat"), file("part.mat"), template),
        file("shape.mat")
    );
    // A material the file holds itself counts like a `.mat` file.
    assert_eq!(hull_material(own.clone(), file("part.mat"), template), own);
    assert_eq!(
        hull_material(None, file("part.mat"), template),
        file("part.mat")
    );
    assert_eq!(hull_material(None, None, template), file("template.mat"));
    assert_eq!(hull_material(None, None, None), None);
}

#[test]
fn the_shipped_barrels_body_is_the_steel_of_its_hull() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let read = |p: &str| {
        use ss2_vfs::Vfs;
        vfs.read(&ss2_vfs::VfsPath::new(p).ok()?).ok()
    };
    let bytes = read("Content/SeriousSam2/Models/Generic/Objects/Barrel_08/Barrel.mdl").unwrap();
    let material = body_material(&bytes, DEFAULT_MECHANISM, &read);
    assert!(
        matches!(&material, Some(HullMaterial::File(p)) if p.ends_with("Steel.mat")),
        "{material:?}"
    );
}

#[test]
fn bytes_that_are_no_model_give_no_hull() {
    let none = |_: &str| None;
    assert_eq!(
        PropMechanism::read(b"not a model", DEFAULT_MECHANISM, &none),
        Err(NoHull::Unreadable)
    );
}

#[test]
fn a_hull_has_the_volume_of_its_shape() {
    let at = |kind| hull(kind, Vec3::ZERO, Quat::IDENTITY).place(Vec3::ZERO, Quat::IDENTITY, 1.0);
    let cube = at(HullKind::Box {
        half: Vec3::splat(0.5),
    });
    assert!((cube.volume() - 1.0).abs() < 1e-6);
    let ball = at(HullKind::Sphere { radius: 1.0 });
    assert!((ball.volume() - 4.18879).abs() < 1e-4);
    // A capsule with no straight part is a ball.
    let capsule = at(HullKind::Capsule {
        half_length: 1.0,
        radius: 1.0,
    });
    assert!((capsule.volume() - ball.volume()).abs() < 1e-4);
    let can = at(HullKind::Cylinder {
        half_length: 1.0,
        radius: 1.0,
    });
    assert!((can.volume() - std::f32::consts::TAU).abs() < 1e-4);
    assert!((volume_of(&[cube, cube]) - 2.0).abs() < 1e-6);
}

#[test]
fn a_hull_takes_its_shapes_material_then_its_parts_then_the_templates() {
    let own = |s: &str| Some(s.to_string());
    let template = own("template.mat");
    let template = template.as_ref();
    assert_eq!(
        hull_material(own("shape.mat"), own("part.mat"), template),
        own("shape.mat")
    );
    assert_eq!(
        hull_material(None, own("part.mat"), template),
        own("part.mat")
    );
    assert_eq!(hull_material(None, None, template), own("template.mat"));
    assert_eq!(hull_material(None, None, None), None);
}

#[test]
fn the_shipped_barrels_body_is_the_steel_of_its_hull() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let read = |p: &str| {
        use ss2_vfs::Vfs;
        vfs.read(&ss2_vfs::VfsPath::new(p).ok()?).ok()
    };
    let bytes = read("Content/SeriousSam2/Models/Generic/Objects/Barrel_08/Barrel.mdl").unwrap();
    let material = body_material(&bytes, DEFAULT_MECHANISM, &read).unwrap();
    assert!(material.ends_with("Steel.mat"), "{material}");
}
