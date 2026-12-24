//! Offscreen frames of a real level with and without its particle effects (data and GPU gated; `SS2_FRAMES_OUT` keeps
//! the PNGs).

use crate::cli::LevelView;
use crate::test_frames::{differing_pixels, pixel, shot_view};

/// `1_3_village`'s torch by the first hut (an auto-start `Fire_Small.pfx` effect entity): with the particles a flame
/// burns on top of it, brighter and redder than the dusk behind; without them there is only the torch's stick.
#[test]
fn a_level_effect_entity_is_drawn() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let view = |no_particles| LevelView {
        no_particles,
        eye: Some([204.47, 8.99, -222.27]),
        look: Some([204.47, 9.09, -225.27]),
        ..LevelView::default()
    };
    let size = (480, 270);
    let Some(with) = shot_view("1_3_village", "village_torch_particles", size, view(false)) else {
        return;
    };
    let without = shot_view("1_3_village", "village_torch_none", size, view(true)).unwrap();
    let n = differing_pixels(&with, &without);
    // The flame sits below the centre of the view, on top of the torch: the brightest red there.
    let brightest = |img: &[u8]| {
        (220..260)
            .flat_map(|x| (180..230).map(move |y| (x, y)))
            .map(|(x, y)| pixel(img, size.0, x, y))
            .max_by_key(|p| u32::from(p[0]) * 2 - u32::from(p[2]).min(u32::from(p[0]) * 2))
            .unwrap()
    };
    let (flame, bare) = (brightest(&with), brightest(&without));
    eprintln!("village torch: {n} pixels differ; brightest red {flame:?} with, {bare:?} without");
    assert!(n > 200, "no flame drawn: {n} pixels differ");
    // Redder, not only brighter: the stick's lit top is pale but bright since lightmaps are doubled (T04-068).
    let redness = |p: [u8; 3]| i32::from(p[0]) - i32::from(p[2]);
    assert!(
        flame[0] > 200 && redness(flame) > redness(bare) + 40 && flame[0] > flame[2],
        "{flame:?} vs {bare:?}"
    );
}

/// `1_1_jungle`'s volcano smoke (T04-069): its particles live up to eight seconds and start at once, so a level shot
/// runs the effects eight seconds for the column to reach its full height (two, as before, left a stub).
#[test]
fn the_volcano_smoke_settles_in_its_particles_longest_life() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut files = super::EffectFiles::new();
    let smoke = super::load_file(
        &mut files,
        &vfs,
        "Content/SeriousSam2/Effects/Generic/Smoke/VolcanoSmoke_Big.pfx",
    )
    .expect("the volcano smoke reads");
    assert_eq!(super::settle_time(&smoke), 8.0);
}

#[test]
fn a_second_start_of_a_running_effect_plays_it_again() {
    use ss2_game::entities::EffectState::{Started, Stopped};
    assert!(super::begins_anew((Started, 1), (Started, 2)));
    assert!(!super::begins_anew((Started, 2), (Started, 2)));
    assert!(super::begins_anew((Started, 2), (Stopped, 2)));
    assert!(!super::begins_anew((Stopped, 1), (Stopped, 2)));
}

#[test]
fn a_one_shot_that_has_played_out_is_over_and_the_rest_are_not() {
    use ss2_game::entities::EffectState::{Started, Stopped};
    assert!(super::is_over(Some(2.0), Started, Some(2.0)));
    assert!(
        !super::is_over(Some(2.0), Started, Some(1.9)),
        "still going"
    );
    assert!(!super::is_over(None, Started, Some(100.0)), "a loop");
    assert!(!super::is_over(Some(2.0), Started, None), "start unknown");
    assert!(!super::is_over(Some(2.0), Stopped, Some(100.0)));
}
