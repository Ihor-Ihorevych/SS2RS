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

/// A file in the shape of a world that stores a model (T09-154): two holders of templates, and a
/// configuration (object 9) that refers to the second. Its template has a ball at the middle of
/// the fixed part `Root`, and one 0.25 m over the middle of the part `Arm`, which is 1 m up.
pub(crate) fn world_with_a_model() -> Vec<u8> {
    use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};
    let mut meta = MetaBuilder::new();
    let (root, arm) = (meta.identifier("Root"), meta.identifier("Arm"));
    let default = meta.identifier(DEFAULT_MECHANISM);
    let class = |id, name, parent, members: &[(&str, u32)]| {
        TypeBlock::class(id, name, 2, 5, parent, members)
    };
    for block in [
        TypeBlock::primitive(0, "FLOAT", 4, 4),
        TypeBlock::primitive(1, "IDENT", 4, 4),
        TypeBlock::primitive(2, "SLONG", 4, 4),
        class(
            3,
            "Quaternion4f",
            None,
            &[("1", 0), ("2", 0), ("3", 0), ("4", 0)],
        ),
        class(4, "Vector3f", None, &[("1", 0), ("2", 0), ("3", 0)]),
        class(5, "QuatVect", None, &[("1", 3), ("2", 4)]),
        class(
            6,
            "CPrimitiveDesc",
            None,
            &[("1", 2), ("2", 0), ("3", 0), ("4", 0)],
        ),
        class(7, "CHullTemplate", None, &[("1", 5)]),
        class(8, "CPrimitiveHullTemplate", Some(7), &[("1", 6)]),
        TypeBlock::pointer(9, "CHullTemplate*", 7),
        class(10, "CMechanismShapeTemplate", None, &[("4", 9)]),
        TypeBlock::short(11, "CStaticArray<CMechanismShapeTemplate>", 0, 6, 10),
        TypeBlock::short(12, "CStaticArray<CMechanismPartTemplate>", 0, 6, 13),
        class(
            13,
            "CMechanismPartTemplate",
            None,
            &[("1", 1), ("2", 5), ("5", 11), ("6", 12)],
        ),
        class(14, "CMechanismTemplate", None, &[("1", 1), ("3", 13)]),
        TypeBlock::dynamic_container(15, "CDynamicContainer<CMechanismTemplate>", 14),
        class(16, "CMechanismTemplateHolder", None, &[("1", 15)]),
        TypeBlock::pointer(17, "CMechanismTemplateHolder*", 16),
        class(18, "CModelConfiguration", None, &[("1", 17)]),
    ] {
        meta.type_block(block);
    }
    let place = |b: ObjectBytes, y: f32| {
        [0.0, 0.0, 0.0, 1.0, 0.0, y, 0.0]
            .into_iter()
            .fold(b, ObjectBytes::f32)
    };
    let ball = |y: f32, diameter: f32| {
        place(ObjectBytes::new(), y)
            .i32(0)
            .f32(diameter)
            .f32(0.0)
            .f32(0.0)
            .finish()
    };
    meta.object(1, 8, ball(0.25, 0.5))
        .object(2, 8, ball(0.0, 0.5));
    meta.object(3, 8, ball(0.0, 8.0));
    // The part `Root` with the ball `hull`, up to its list of children.
    let part = |b: ObjectBytes, name: u32, y: f32, hull: u32| {
        place(b.u32(name), y)
            .array_header(b"STAR", 1)
            .object_ref(Some(hull))
    };
    let decoy = part(ObjectBytes::new().u32(default), root, 0.0, 3).array_header(b"STAR", 0);
    meta.object(4, 14, decoy.finish());
    let both = part(ObjectBytes::new().u32(default), root, 0.0, 2).array_header(b"STAR", 1);
    let both = part(both, arm, 1.0, 1).array_header(b"STAR", 0);
    meta.object(5, 14, both.finish());
    meta.object(6, 16, ObjectBytes::new().dynamic_container(&[4]).finish());
    meta.object(7, 16, ObjectBytes::new().dynamic_container(&[5]).finish());
    meta.object(9, 18, ObjectBytes::new().object_ref(Some(7)).finish());
    meta.build().unwrap()
}

#[test]
fn a_model_stored_in_a_world_gives_the_hulls_of_the_holder_it_refers_to() {
    let bytes = world_with_a_model();
    let container = Container::parse(&bytes).unwrap();
    let decoded = container.decode_objects().unwrap();
    let mechanism =
        PropMechanism::read_in_world(&container, &decoded, 9, DEFAULT_MECHANISM).unwrap();
    let at: Vec<f32> = mechanism.hulls.iter().map(|h| h.position.y).collect();
    assert_eq!(at, [0.0, 1.25]);
    assert_eq!(
        PropMechanism::read_in_world(&container, &decoded, 9, "Ragdoll"),
        Err(NoHull::NoSuchName)
    );
}

#[test]
fn a_part_named_as_a_bone_takes_its_hulls_to_that_bone() {
    let bytes = world_with_a_model();
    // The decoy holder is the file's first; the bones say where its `Root` is.
    let bones = |name: &str| {
        (name == "Root")
            .then(|| {
                Pose::of_bone(Mat4::from_rotation_translation(
                    Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
                    Vec3::new(2.0, 0.0, 0.0),
                ))
            })
            .flatten()
    };
    let moved = PropMechanism::read_posed(&bytes, DEFAULT_MECHANISM, &|_| None, &bones).unwrap();
    assert!((moved.hulls[0].position - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-5);
    assert!(moved.hulls[0].rotation.angle_between(Quat::IDENTITY) > 1.5);
    // A part with no bone of its name stays where the template has it.
    let still = PropMechanism::read(&bytes, DEFAULT_MECHANISM, &|_| None).unwrap();
    assert_eq!(still.hulls[0].position, Vec3::ZERO);
}
