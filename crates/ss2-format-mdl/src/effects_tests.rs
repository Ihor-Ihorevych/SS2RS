use ss2_core::math::{Quat, Vec3};
use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};

use super::*;

fn types(b: &mut MetaBuilder) {
    b.type_block(TypeBlock::primitive(0, "INDEX", 4, 4));
    b.type_block(TypeBlock::primitive(1, "FLOAT", 4, 4));
    b.type_block(TypeBlock::primitive(2, "IDENT", 4, 4));
    b.type_block(TypeBlock::enumeration(3, "EPlatform", 4));
    b.type_block(TypeBlock::class(4, "CResource", 1, 5, None, &[("1", 0)]));
    b.type_block(TypeBlock::class(
        5,
        "Vector3f",
        1,
        5,
        None,
        &[("1", 1), ("2", 1), ("3", 1)],
    ));
    b.type_block(TypeBlock::class(
        6,
        "Quaternion4f",
        1,
        5,
        None,
        &[("1", 1), ("2", 1), ("3", 1), ("4", 1)],
    ));
    b.type_block(TypeBlock::class(
        7,
        "QuatVect",
        1,
        5,
        None,
        &[("1", 6), ("2", 5)],
    ));
    b.type_block(TypeBlock::pointer(8, "CEffect*", 101));
    b.type_block(TypeBlock::pointer(9, "CBaseDFX*", 11));
    b.type_block(TypeBlock::pointer(10, "CDFXDistribution*", 13));
    b.type_block(TypeBlock::class(
        11,
        "CBaseDFX",
        1,
        5,
        None,
        &[("2", 10), ("bde_bTransferVelocity", 0)],
    ));
    b.type_block(TypeBlock::class(30, "CDFXDebris", 1, 5, Some(11), &[]));
    b.type_block(TypeBlock::class(
        12,
        "CWeightedParticlesEffect",
        1,
        5,
        None,
        &[("1", 0), ("2", 8), ("3", 1)],
    ));
    b.type_block(TypeBlock::class(
        13,
        "CDFXDistribution",
        1,
        5,
        None,
        &[("3", 2), ("1", 7)],
    ));
    b.type_block(TypeBlock::short(
        14,
        "CStaticArray<CWeightedParticlesEffect>",
        0,
        6,
        12,
    ));
    b.type_block(TypeBlock::class(
        15,
        "CDFXParticles",
        1,
        5,
        Some(11),
        &[("1", 14)],
    ));
    b.type_block(TypeBlock::pointer(29, "CBaseSound*", 103));
    b.type_block(TypeBlock::class(
        16,
        "CDFXSound",
        1,
        5,
        Some(11),
        &[("1", 29), ("2", 1), ("3", 1), ("11", 1), ("4", 1), ("5", 1)],
    ));
    b.type_block(TypeBlock::short(17, "CStaticArray<CBaseDFX*>", 0, 8, 9));
    b.type_block(TypeBlock::class(
        18,
        "CDestructionConfig",
        1,
        5,
        None,
        &[("9", 3), ("3", 17)],
    ));
    b.type_block(TypeBlock::pointer(19, "CDestructionConfig*", 18));
    b.type_block(TypeBlock::short(
        20,
        "CStaticArray<CDestructionConfig*>",
        0,
        8,
        19,
    ));
    b.type_block(TypeBlock::class(
        21,
        "CDestructionHolder",
        1,
        5,
        None,
        &[("1", 20)],
    ));
    b.type_block(TypeBlock::pointer(22, "CDestructionHolder*", 21));
    b.type_block(TypeBlock::class(
        23,
        "CModelConfiguration",
        1,
        5,
        Some(4),
        &[("14", 22)],
    ));
    b.type_block(TypeBlock::pointer(24, "CMaterialAttributes*", 102));
    b.type_block(TypeBlock::class(
        25,
        "CMechanismTemplate",
        1,
        5,
        None,
        &[("1", 2), ("4", 24)],
    ));
    b.type_block(TypeBlock::pointer(26, "CMechanismTemplate*", 25));
    b.type_block(TypeBlock::short(
        27,
        "CStaticArray<CMechanismTemplate*>",
        0,
        8,
        26,
    ));
    b.type_block(TypeBlock::class(
        28,
        "CMechanismTemplateHolder",
        1,
        5,
        None,
        &[("1", 27)],
    ));
}

/// A model with one destruction configuration for the PC (a particle effect with two alternatives placed 1.5 m up,
/// and a sound) and one for the others, and two mechanism templates.
fn model(with_holder: bool) -> Vec<u8> {
    let mut b = MetaBuilder::new();
    let burst = b.file_ref("Content/Test/Effects/Burst.pfx", 0);
    let flesh = b.file_ref("Content/Test/Materials/Flesh.mat", 0);
    let bones = b.file_ref("Content/Test/Materials/Bones.mat", 0);
    b.external_type(101, "CEffect");
    b.external_type(102, "CMaterialAttributes");
    b.external_type(103, "CBaseSound");
    let crash = b.file_ref("Content/Test/Sounds/Crash.wav", 0);
    types(&mut b);
    let none = b.identifier("");
    let ragdoll = b.identifier("Ragdoll");
    let default = b.identifier("Default");
    b.external_object(40, burst, 1, 101);
    b.external_object(41, flesh, 1, 102);
    b.external_object(42, bones, 1, 102);
    b.external_object(43, crash, 1, 103);
    b.object(
        1,
        23,
        ObjectBytes::new()
            .i32(1)
            .object_ref(with_holder.then_some(2))
            .finish(),
    );
    b.object(
        2,
        21,
        ObjectBytes::new().dynamic_container(&[3, 4]).finish(),
    );
    b.object(
        3,
        18,
        ObjectBytes::new()
            .u32(0xFFFF_FFFD)
            .dynamic_container(&[6, 5, 11, 12])
            .finish(),
    );
    b.object(
        4,
        18,
        ObjectBytes::new()
            .u32(0xFFFF_FFFE)
            .dynamic_container(&[])
            .finish(),
    );
    b.object(
        5,
        15,
        ObjectBytes::new()
            .object_ref(Some(7))
            .i32(1)
            .array_header(b"STAR", 2)
            .i32(1)
            .object_ref(Some(40))
            .f32(1.25)
            .i32(3)
            .object_ref(None)
            .f32(1.0)
            .finish(),
    );
    b.object(
        6,
        16,
        ObjectBytes::new()
            .object_ref(None)
            .i32(1)
            .object_ref(Some(43))
            .f32(0.8)
            .f32(1.0)
            .f32(0.05)
            .f32(10.0)
            .f32(150.0)
            .finish(),
    );
    for (id, carries) in [(11, 0), (12, 1)] {
        b.object(
            id,
            30,
            ObjectBytes::new().object_ref(None).i32(carries).finish(),
        );
    }
    b.object(
        7,
        13,
        ObjectBytes::new()
            .u32(none)
            .f32(0.0)
            .f32(0.0)
            .f32(0.0)
            .f32(1.0)
            .f32(0.0)
            .f32(1.5)
            .f32(-0.25)
            .finish(),
    );
    b.object(
        8,
        28,
        ObjectBytes::new().dynamic_container(&[9, 10]).finish(),
    );
    b.object(
        9,
        25,
        ObjectBytes::new()
            .u32(ragdoll)
            .object_ref(Some(41))
            .finish(),
    );
    b.object(
        10,
        25,
        ObjectBytes::new()
            .u32(default)
            .object_ref(Some(42))
            .finish(),
    );
    b.build().unwrap()
}

#[test]
fn the_effects_of_each_destruction_configuration_are_read() {
    let configs = destruction_particles(&model(true)).unwrap();
    assert_eq!(configs.len(), 2);
    assert!(configs[0].is_for_pc() && !configs[1].is_for_pc());
    assert!(configs[1].particles.is_empty() && configs[1].sounds.is_empty());
    assert_eq!(
        configs[0].sounds,
        [DestructionSound {
            sound: "Content/Test/Sounds/Crash.wav".into(),
            volume: 0.8,
            pitch: 1.0,
            variation: 0.05,
            hot_spot: 10.0,
            fall_off: 150.0,
        }]
    );
    let [p] = configs[0].particles.as_slice() else {
        panic!("one particle effect (the sound is not one): {configs:?}");
    };
    assert_eq!(p.translation, Vec3::new(0.0, 1.5, -0.25));
    assert_eq!((p.rotation, p.bone.as_str()), (Quat::IDENTITY, ""));
    let carries: Vec<bool> = configs[0]
        .debris
        .iter()
        .map(|d| d.transfer_velocity)
        .collect();
    assert_eq!(carries, [false, true]);
    assert_eq!(
        p.alternatives,
        [
            WeightedParticles {
                weight: 1,
                effect: Some("Content/Test/Effects/Burst.pfx".into()),
                scale: 1.25,
            },
            WeightedParticles {
                weight: 3,
                effect: None,
                scale: 1.0,
            },
        ]
    );
    assert!(destruction_particles(&model(false)).unwrap().is_empty());
    assert!(destruction_particles(b"junk").is_err());
}

#[test]
fn the_default_mechanism_s_material_is_the_models_surface() {
    let none = |_: &str| None;
    assert_eq!(
        mechanism_material(&model(true), &none).as_deref(),
        Some("Content/Test/Materials/Bones.mat")
    );
    assert_eq!(mechanism_material(b"junk", &none), None);
}

#[test]
fn parts_that_list_themselves_are_read_once() {
    let mut b = MetaBuilder::new();
    let default = b.identifier("Default");
    b.type_block(TypeBlock::primitive(0, "IDENT", 4, 4));
    b.type_block(TypeBlock::short(1, "CDynamicContainer<CPart>", 0, 8, 2));
    b.type_block(TypeBlock::pointer(2, "CMechanismPartTemplate*", 3));
    b.type_block(TypeBlock::class(
        3,
        "CMechanismPartTemplate",
        1,
        5,
        None,
        &[("6", 1)],
    ));
    b.type_block(TypeBlock::class(
        4,
        "CMechanismTemplate",
        1,
        5,
        None,
        &[("1", 0), ("3", 2)],
    ));
    b.type_block(TypeBlock::pointer(5, "CMechanismTemplate*", 4));
    b.type_block(TypeBlock::short(
        6,
        "CStaticArray<CMechanismTemplate*>",
        0,
        8,
        5,
    ));
    b.type_block(TypeBlock::class(
        7,
        "CMechanismTemplateHolder",
        1,
        5,
        None,
        &[("1", 6)],
    ));
    b.object(1, 7, ObjectBytes::new().dynamic_container(&[2]).finish());
    b.object(
        2,
        4,
        ObjectBytes::new().u32(default).object_ref(Some(3)).finish(),
    );
    b.object(3, 3, ObjectBytes::new().dynamic_container(&[3; 8]).finish());
    assert_eq!(mechanism_material(&b.build().unwrap(), &|_| None), None);
}

#[test]
fn damaged_files_do_not_panic() {
    let good = model(true);
    for len in (0..good.len()).step_by(7) {
        let _ = destruction_particles(&good[..len]);
        let _ = mechanism_material(&good[..len], &|_| None);
    }
    for i in (0..good.len()).step_by(3) {
        let mut bad = good.clone();
        bad[i] ^= 0x5A;
        let _ = destruction_particles(&bad);
        let _ = mechanism_material(&bad, &|_| None);
    }
}

#[test]
fn a_destruction_shaker_is_read_from_the_bears_model() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let path = ss2_vfs::VfsPath::new("Content/SeriousSam2/Models/Animals/Bear/Bear2.mdl").unwrap();
    let bytes = ss2_vfs::Vfs::read(&vfs, &path).unwrap();
    let configs = destruction_particles(&bytes).unwrap();
    let shakers: Vec<_> = configs.iter().flat_map(|c| &c.shakers).collect();
    let [shaker] = shakers.as_slice() else {
        panic!("one shaker: {configs:?}");
    };
    assert_eq!(
        (shaker.hot_spot, shaker.fall_off, shaker.damping),
        (20.0, 50.0, 5.0)
    );
    assert_eq!(
        (shaker.y_intensity, shaker.z_intensity, shaker.b_intensity),
        (0.1, 0.1, 1.0)
    );
}

#[test]
fn a_debris_pieces_toughness_and_timer_are_read_from_retail_models() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let alternatives = |path: &str| {
        let path = ss2_vfs::VfsPath::new(path).unwrap();
        let bytes = ss2_vfs::Vfs::read(&vfs, &path).unwrap();
        let configs = destruction_particles(&bytes).unwrap();
        configs
            .iter()
            .flat_map(|c| &c.debris)
            .flat_map(|d| d.alternatives.clone())
            .collect::<Vec<_>>()
    };
    // A palm's leaves never break by a touch and just go; a computer's pieces break with their time.
    let palm = alternatives("Content/SeriousSam2/Models/Levels/01_Mdigbo/Plants/Palm_01/Palm.mdl");
    assert!(!palm.is_empty() && palm.iter().all(|a| a.toughness == 4 && !a.explode_on_timer));
    let computer = alternatives(
        "Content/SeriousSam2/Models/Levels/06_Kronor/Architecture/Computer_04/Computer.mdl",
    );
    assert!(!computer.is_empty() && computer.iter().all(|a| a.explode_on_timer));
}

#[test]
fn an_enemys_debris_names_its_bone() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let path =
        ss2_vfs::VfsPath::new("Content/SeriousSam2/Models/Enemies/Albino/Albino.mdl").unwrap();
    let bytes = ss2_vfs::Vfs::read(&vfs, &path).unwrap();
    let configs = destruction_particles(&bytes).unwrap();
    let bones: Vec<_> = configs
        .iter()
        .flat_map(|c| &c.debris)
        .map(|d| d.bone.as_str())
        .collect();
    assert!(bones.iter().any(|b| !b.is_empty()), "{bones:?}");
}
