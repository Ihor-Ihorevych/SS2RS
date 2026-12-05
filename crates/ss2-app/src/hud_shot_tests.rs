//! The HUD in offscreen frames of a real level (T10-003; data and GPU gated): the HUD region changes when the values
//! change, the picture is laid out for 16:9 and 4:3, a cutscene hides it. Setting `SS2_FRAMES_OUT` to a folder keeps the
//! PNGs to look at.

use crate::cli::{HudShot, LevelView};
use crate::test_frames::shot_view;

const LEVEL: &str = "3_2_chifang_city";

fn shot(name: &str, size: (u32, u32), view: LevelView) -> Option<Vec<u8>> {
    shot_view(LEVEL, name, size, view)
}

fn hud(f: impl FnOnce(&mut HudShot)) -> LevelView {
    let mut h = HudShot::default();
    f(&mut h);
    LevelView {
        hud: Some(h),
        ..LevelView::default()
    }
}

/// How many pixels of the rectangle `[x0, x1) x [y0, y1)` (fractions of the window) differ between two frames.
fn region_diff(a: &[u8], b: &[u8], size: (u32, u32), r: (f32, f32, f32, f32)) -> usize {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let mut n = 0;
    for y in (r.1 * h) as u32..(r.3 * h) as u32 {
        for x in (r.0 * w) as u32..(r.2 * w) as u32 {
            let i = ((y * size.0 + x) * 4) as usize;
            if (0..3).any(|c| a[i + c].abs_diff(b[i + c]) > 16) {
                n += 1;
            }
        }
    }
    n
}

const BOTTOM_LEFT: (f32, f32, f32, f32) = (0.0, 0.78, 0.30, 1.0);
const BOTTOM_RIGHT: (f32, f32, f32, f32) = (0.80, 0.78, 1.0, 1.0);
const CENTRE: (f32, f32, f32, f32) = (0.46, 0.44, 0.54, 0.56);
const TOP_LEFT: (f32, f32, f32, f32) = (0.0, 0.0, 0.12, 0.25);
/// Away from every element and from the weapon: the upper middle left of the picture.
const QUIET: (f32, f32, f32, f32) = (0.30, 0.10, 0.45, 0.35);

#[test]
fn the_hud_draws_and_follows_health_armor_and_ammunition_at_16_by_9_and_4_by_3() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    for size in [(640, 360), (640, 480)] {
        let tag = format!("{}x{}", size.0, size.1);
        let Some(none) = shot(&format!("hud_none_{tag}"), size, LevelView::default()) else {
            return;
        };
        let full = shot(
            &format!("hud_full_{tag}"),
            size,
            hud(|h| {
                h.health = Some(150.0);
                h.armor = Some(60.0);
                h.weapon = Some(7);
                h.ammo = Some(24);
                h.lives = Some(3);
                h.score = Some(12_500);
            }),
        )
        .unwrap();
        // The HUD is there: bottom left (health, armour), bottom right (ammunition), the crosshair, the top
        // left (lives) and nowhere else. (The grenade launcher in hand also changes the picture, so the quiet
        // region is compared between two shots of the same weapon below.)
        for (name, region) in [
            ("bottom left", BOTTOM_LEFT),
            ("bottom right", BOTTOM_RIGHT),
            ("centre", CENTRE),
            ("top left", TOP_LEFT),
        ] {
            assert!(
                region_diff(&none, &full, size, region) > 40,
                "{tag}: the HUD changes the {name}"
            );
        }
        // Values change their own region only.
        let weak = shot(
            &format!("hud_weak_{tag}"),
            size,
            hud(|h| {
                h.health = Some(30.0);
                h.armor = Some(60.0);
                h.weapon = Some(7);
                h.ammo = Some(24);
                h.lives = Some(3);
                h.score = Some(12_500);
            }),
        )
        .unwrap();
        assert!(
            region_diff(&full, &weak, size, BOTTOM_LEFT) > 100,
            "{tag}: less health changes the bars and the number"
        );
        assert_eq!(
            region_diff(&full, &weak, size, BOTTOM_RIGHT),
            0,
            "{tag}: not the ammunition"
        );
        assert_eq!(
            region_diff(&full, &weak, size, QUIET),
            0,
            "{tag}: not the world"
        );
        let low_ammo = shot(
            &format!("hud_ammo_{tag}"),
            size,
            hud(|h| {
                h.health = Some(150.0);
                h.armor = Some(60.0);
                h.weapon = Some(7);
                h.ammo = Some(3);
                h.lives = Some(3);
                h.score = Some(12_500);
            }),
        )
        .unwrap();
        assert!(
            region_diff(&full, &low_ammo, size, BOTTOM_RIGHT) > 10,
            "{tag}: the ammunition number changes"
        );
        assert_eq!(
            region_diff(&full, &low_ammo, size, BOTTOM_LEFT),
            0,
            "{tag}: not the health"
        );
        let no_armor = shot(
            &format!("hud_noarmor_{tag}"),
            size,
            hud(|h| {
                h.health = Some(150.0);
                h.armor = Some(0.0);
                h.weapon = Some(7);
                h.ammo = Some(24);
                h.lives = Some(3);
                h.score = Some(12_500);
            }),
        )
        .unwrap();
        assert!(
            region_diff(&full, &no_armor, size, BOTTOM_LEFT) > 100,
            "{tag}: no armour, no armour element"
        );
    }
}

#[test]
fn a_hit_flashes_the_edge_it_came_from_and_a_script_line_is_shown_for_its_stay() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let size = (640, 360);
    let base = |f: &dyn Fn(&mut HudShot)| {
        let mut view = hud(|h| f(h));
        view.script = 2.0;
        view
    };
    // Without running the scripts no line is queued.
    let Some(plain) = shot("hud_plain_s0", size, hud(|h| h.age = Some(0.8))) else {
        return;
    };
    // The scripts of the level say a line within the first two seconds; after the stay it is gone.
    let early = shot("hud_line_early", size, base(&|h| h.age = Some(0.8))).unwrap();
    let late = shot("hud_line_late", size, base(&|h| h.age = Some(60.0))).unwrap();
    let line = (0.15, 0.68, 0.85, 0.80);
    assert!(
        region_diff(&early, &late, size, line) > 200,
        "the script's line is drawn mid-stay and gone after it"
    );
    assert_eq!(
        region_diff(&plain, &late, size, line),
        0,
        "after the stay the line's region is as in a shot with no line"
    );
    // A hit from the left reddens the left edge, not the right one.
    let hurt = shot(
        "hud_hit_left",
        size,
        base(&|h| {
            h.age = Some(0.2);
            h.hit = Some([-1.0, 0.0, 0.1, 40.0]);
        }),
    )
    .unwrap();
    let (w, h) = size;
    let red = |p: &[u8], x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        i32::from(p[i]) - i32::from(p[i + 2])
    };
    let (mut left, mut right, mut left_before) = (0, 0, 0);
    for y in h / 4..h * 3 / 4 {
        left += red(&hurt, 4, y);
        right += red(&hurt, w - 5, y);
        left_before += red(&late, 4, y);
    }
    assert!(
        left > left_before + 10 * (h as i32 / 2),
        "the left edge is redder: {left} against {left_before}"
    );
    assert!(
        left > right + 10 * (h as i32 / 2),
        "and the right one is not: {left} against {right}"
    );
}

#[test]
fn a_cutscene_hides_the_hud() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let size = (640, 480);
    let during = |hud_on: bool| LevelView {
        script: 4.5,
        hud: hud_on.then(HudShot::default),
        ..LevelView::default()
    };
    let Some(without) = shot("hud_cutscene_off", size, during(false)) else {
        return;
    };
    let with = shot("hud_cutscene_on", size, during(true)).unwrap();
    assert_eq!(
        without, with,
        "the cutscene frame is the same with the HUD on"
    );
}
