use ss2_format_rsc::Graph as FileGraph;

use super::*;

fn graph(points: &[[f32; 2]]) -> FileGraph {
    let class = if points.len() == 1 {
        "CValueGraph"
    } else {
        "CLinearGraph"
    };
    FileGraph {
        class: class.to_owned(),
        points: points.to_vec(),
    }
}

fn camera(name: &str, pitch: (f32, f32), behind: &[[f32; 2]], above: &[[f32; 2]]) -> Camera {
    Camera {
        name: name.to_owned(),
        behind_distance_over_pitch: graph(behind),
        above_distance_over_pitch: graph(above),
        min_pitch: pitch.0,
        max_pitch: pitch.1,
    }
}

#[test]
fn a_camera_a_mod_changes_is_the_files() {
    let changed = camera(
        "3rdPersonCamera_Close",
        (-90.0, 90.0),
        &[[0.0, 4.0], [45.0, 2.5]],
        &[[0.0, 0.65], [10.0, 0.65], [45.0, 1.35]],
    );
    let read = Cameras::of(&[changed]).named("3rdPersonCamera_Close");
    assert_eq!(read.max_pitch, 90f32.to_radians());
    assert!((read.behind_at(22.5f32.to_radians()) - 3.25).abs() < 1e-4);
    assert!((read.above_at(0.0) - 0.65).abs() < 1e-6);
}

/// The table has the file's numbers to six digits: a save must have the table's, which every build reads.
#[test]
fn a_camera_that_differs_in_the_last_digits_is_the_tables() {
    let file = [
        camera(
            "HelicopterCamera",
            (-45.0, 45.0),
            &[[-2.095_118, 23.049_309], [84.171_49, 22.299_309]],
            &[[-0.927_51, 8.50837], [88.09094, 8.102_818]],
        ),
        camera(
            "3rdPersonRideCamera",
            (-30.0, 35.0),
            &[[0.0, 5.86]],
            &[[0.0, 1.646_001]],
        ),
    ];
    let cameras = Cameras::of(&file);
    assert_eq!(
        cameras.named("HelicopterCamera"),
        RideCamera::named("HelicopterCamera")
    );
    // A centimetre is a change.
    assert_eq!(cameras.named("3rdPersonRideCamera").behind_at(0.0), 5.86);
}

#[test]
fn a_name_the_file_lacks_is_ten_metres_behind_and_one_above() {
    let file = [camera("Other", (-1.0, 1.0), &[[0.0, 2.0]], &[[0.0, 3.0]])];
    let read = Cameras::of(&file).named("3rdPersonDeathCamera");
    assert_eq!((read.behind_at(0.3), read.above_at(0.3)), (10.0, 1.0));
    // Without a file it is the table that answers.
    let no_file = Cameras::read(&ss2_vfs::MemoryVfs::new());
    for name in ["TurretsCamera", "NoSuchCamera"] {
        assert_eq!(no_file.named(name), RideCamera::named(name));
    }
}

#[test]
fn a_camera_that_cannot_be_used_is_left_out() {
    let bad = [
        camera("A", (0.0, 1.0), &[], &[[0.0, 1.0]]),
        camera("B", (0.0, 1.0), &[[0.0, f32::NAN]], &[[0.0, 1.0]]),
        camera("C", (1.0, 0.0), &[[0.0, 1.0]], &[[0.0, 1.0]]),
        camera("D", (f32::NAN, 0.0), &[[0.0, 1.0]], &[[0.0, 1.0]]),
    ];
    let cameras = Cameras::of(&bad);
    for name in ["A", "B", "C", "D"] {
        assert_eq!(cameras.named(name), RideCamera::unnamed(), "{name}");
    }
}

#[test]
fn a_saved_game_keeps_a_mods_camera_and_refuses_nonsense() {
    let changed = camera(
        "X",
        (-60.0, 60.0),
        &[[0.0, 5.0], [90.0, 4.0]],
        &[[0.0, 0.5]],
    );
    let camera = Cameras::of(&[changed]).named("X");
    let saved = rmp_serde::to_vec_named(&camera).unwrap();
    assert_eq!(rmp_serde::from_slice::<RideCamera>(&saved).unwrap(), camera);
    // The bytes are those of the slices of 0.1.1.
    let slice: &[(f32, f32)] = &[(0.0, 5.0), (90.0, 4.0)];
    assert_eq!(
        rmp_serde::to_vec_named(&camera.behind).unwrap(),
        rmp_serde::to_vec_named(slice).unwrap()
    );
    let not_a_number = vec![(0.0, f32::NAN)];
    for behind in [Vec::new(), vec![(0.0, 1.0); MOST_POINTS + 1], not_a_number] {
        let nonsense = RideCamera {
            behind: behind.into(),
            ..camera.clone()
        };
        let saved = rmp_serde::to_vec_named(&nonsense).unwrap();
        assert!(rmp_serde::from_slice::<RideCamera>(&saved).is_err());
    }
}

/// The game's own file gives exactly the table, whose graphs an older build finds in a save (data-gated).
#[test]
fn the_games_own_file_is_the_table() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let cameras = Cameras::read(&vfs);
    assert_eq!(cameras.read.as_ref().map(Vec::len), Some(18));
    let known = |(name, _): &&(String, RideCamera)| in_table(name).is_some();
    let known: Vec<_> = cameras.read.iter().flatten().filter(known).collect();
    assert_eq!(known.len(), 11);
    for (name, camera) in known {
        assert_eq!(*camera, RideCamera::named(name), "{name}");
    }
}
