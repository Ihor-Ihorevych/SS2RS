//! Unit tests of [`super::SniperZoom`] and the data-gated loader against the retail sniper files
//! (`docs/re/weapon-view.md` section 6, test vector 5: 0 s -> 0.5, 0.4 s -> 0.375, 0.8 s -> 0.25).

use super::*;

const SINGLE_PLAYER: ZoomParams = ZoomParams {
    min_factor: 2.0,
    max_factor: 4.0,
    full_zooming_time: 0.8,
    damage: 75.0,
    zoom_damage: 300.0,
};

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

#[test]
fn the_multiplier_ramps_from_half_to_a_quarter_over_eight_tenths_of_a_second() {
    let mut zoom = SniperZoom::new(SINGLE_PLAYER);
    assert_eq!(zoom.fov_multiplier(), 1.0, "zoomed out");
    assert!(zoom.toggle());
    assert!(close(zoom.fov_multiplier(), 0.5), "the press");
    zoom.step(0.4);
    assert!(close(zoom.fov_multiplier(), 0.375), "half way");
    zoom.step(0.4);
    assert!(close(zoom.fov_multiplier(), 0.25), "fully zoomed");
    zoom.step(5.0);
    assert!(close(zoom.fov_multiplier(), 0.25), "stays there");
}

#[test]
fn the_second_press_and_a_put_down_zoom_out_and_the_next_zoom_starts_over() {
    let mut zoom = SniperZoom::new(SINGLE_PLAYER);
    zoom.toggle();
    zoom.step(1.0);
    assert!(!zoom.toggle(), "the second press");
    assert_eq!(zoom.fov_multiplier(), 1.0);
    zoom.toggle();
    assert!(
        close(zoom.fov_multiplier(), 0.5),
        "restarts at the first step"
    );
    zoom.step(0.2);
    zoom.deactivate();
    assert!(!zoom.is_zoomed());
    assert_eq!(zoom.damage_scale(), 1.0);
}

#[test]
fn zoomed_bullets_do_four_times_the_damage_in_single_player_and_six_times_in_deathmatch() {
    let mut zoom = SniperZoom::new(SINGLE_PLAYER);
    assert_eq!(zoom.damage_scale(), 1.0);
    zoom.toggle();
    assert_eq!(75.0 * zoom.damage_scale(), 300.0);
    let mut dm = SniperZoom::new(ZoomParams {
        min_factor: 2.0,
        max_factor: 6.0,
        full_zooming_time: 1.0,
        damage: 25.0,
        zoom_damage: 150.0,
    });
    dm.toggle();
    assert_eq!(25.0 * dm.damage_scale(), 150.0);
    dm.step(1.0);
    assert!(close(dm.fov_multiplier(), 1.0 / 6.0));
}

#[test]
fn a_bad_dt_changes_nothing() {
    let mut zoom = SniperZoom::new(SINGLE_PLAYER);
    zoom.toggle();
    let before = zoom;
    for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        zoom.step(dt);
    }
    assert_eq!(zoom, before);
}

#[test]
fn the_retail_files_carry_the_documented_numbers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    assert_eq!(load_zoom_params(&vfs, false).unwrap(), SINGLE_PLAYER);
    assert_eq!(
        load_zoom_params(&vfs, true).unwrap(),
        ZoomParams {
            min_factor: 2.0,
            max_factor: 6.0,
            full_zooming_time: 1.0,
            damage: 25.0,
            zoom_damage: 150.0,
        }
    );
}
