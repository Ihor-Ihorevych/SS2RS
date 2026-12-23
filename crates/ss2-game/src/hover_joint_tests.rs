use ss2_vfs::Vfs;

use super::*;

/// Data-gated: the hover fighter's and the saucer's joints, as their models store them.
#[test]
fn the_hover_models_name_their_rays() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let read = |file: &str| vfs.read(&ss2_vfs::VfsPath::new(file).ok()?).ok();
    let joint_of = |file: &str| {
        let model = crate::model_clips::puppet_model_path(&vfs, file).unwrap();
        Joint::from_model(&read(&model).unwrap(), &read)
    };
    let fighter = joint_of("Content/SeriousSam2/Databases/Puppets/Vehicles/hoverfighter.ep")
        .expect("the hover fighter has a hover joint");
    // The joint is 0.39 m up its part, which stands 0.27 m up the model.
    assert!((fighter.at.y - 0.6628).abs() < 1e-3, "{fighter:?}");
    assert!(
        (fighter.rays[0].offset + 1.25).abs() < 1e-5
            && (fighter.rays[1].offset - 1.25).abs() < 1e-5
    );
    assert!((fighter.rays[0].length - 1.0).abs() < 1e-5);
    assert!((fighter.max_tilt - 60f32.to_radians()).abs() < 1e-5);
    assert!(fighter.front.dot(Vec3::Z) > 0.99);
    // T09-428: its body's own resistance to pitching.
    let inertia = fighter.inertia.expect("the hover fighter has a body");
    println!("hover fighter: {inertia} m^2");
    assert!((0.05..5.0).contains(&inertia), "{inertia}");
    assert!(joint_of("Content/SeriousSam2/Databases/Puppets/Vehicles/hoversaucer.ep").is_some());
}
