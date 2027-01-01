//! Tests of the HUD: layout at several aspect ratios, number formatting, message timing, the damage edges and the
//! frame's content. They use synthetic assets only (a made-up font and picture sizes).

use super::damage::{BAND_WIDTH, FLASH_SECONDS, flash_rgb};
use super::messages::{DEFAULT_STAY, FADE_IN, FADE_OUT, HELD_LINE_STALE, MAX_QUEUED, PICKUP_STAY};
use super::*;

/// A font whose glyph for every printable ASCII character is `w` by `h` texels with advance `adv`, in a 256 by
/// 256 atlas.
fn font(image: HudImage, w: u32, h: u32, adv: i32) -> BitmapFont {
    let mut glyphs = vec![GlyphRect {
        x: 0,
        y: 0,
        w: 1,
        h: 1,
        x_offset: 0,
        advance: adv,
    }];
    let mut table = vec![0u32; 128];
    for code in 32..127u32 {
        glyphs.push(GlyphRect {
            x: (code % 16) * 16,
            y: (code / 16) * 16,
            w: if code == 32 { 0 } else { w },
            h,
            x_offset: 0,
            advance: adv,
        });
        table[code as usize] = glyphs.len() as u32 - 1;
    }
    BitmapFont::new(image, (256, 256), glyphs, table, h as i32).expect("a font")
}

/// T10-219: a letter that is turned is the same cut of the font's sheet at the same place as one that is not.
#[test]
fn a_turned_letter_is_the_same_picture_turned() {
    let font = font(HudImage::MessageFont, 8, 10, 9);
    let at = Vec2 { x: 100.0, y: 50.0 };
    let px = Vec2 { x: 2.0, y: 2.0 };
    let mut out = HudFrame::default();
    font.draw_letters(&mut out, "AA", at, px, HAlign::Left, WHITE, |i| {
        LetterState {
            turn: i as f32,
            ..LetterState::PLAIN
        }
    });
    let [
        HudCmd::Image { rect, uv, .. },
        HudCmd::RotatedImage {
            rect: turned,
            uv: turned_uv,
            angle,
            ..
        },
    ] = &out.cmds[..]
    else {
        panic!("a plain and a turned letter: {:?}", out.cmds);
    };
    assert_eq!((uv, *angle), (turned_uv, 1.0));
    assert_eq!((turned.x, turned.y), (rect.x + 18.0, rect.y));
    assert_eq!((turned.w, turned.h), (rect.w, rect.h));
}

fn size_of(image: HudImage) -> Option<(u32, u32)> {
    Some(match image {
        HudImage::Health | HudImage::Armor | HudImage::Lives | HudImage::Ammo(_) => (256, 256),
        HudImage::Crosshair(_) => (128, 128),
        HudImage::ArrowSide | HudImage::ArrowFlat => (16, 64),
        _ => (8, 32),
    })
}

fn draw(hud: &Hud, window: (u32, u32), state: &HudState) -> HudFrame {
    let numbers = font(HudImage::NumberFont, 8, 10, 9);
    let messages = font(HudImage::MessageFont, 6, 8, 7);
    let res = HudResources {
        numbers: Some(&numbers),
        messages: Some(&messages),
        image_size: &size_of,
    };
    let mut out = HudFrame::default();
    hud.draw(window, state, &res, &mut out);
    out
}

fn images(frame: &HudFrame, wanted: HudImage) -> Vec<Rect> {
    frame
        .cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Image { image, rect, .. } if *image == wanted => Some(*rect),
            _ => None,
        })
        .collect()
}

fn count_of(frame: &HudFrame, wanted: HudImage) -> usize {
    images(frame, wanted).len()
}

fn full_state() -> HudState {
    HudState {
        health: 150.0,
        armor: 80.0,
        ammo: Some(AmmoShown {
            icon: AmmoIcon::Rockets,
            count: Some(24),
        }),
        lives: Some(3),
        score: Some(1200),
        crosshair: Some(CrosshairShown {
            index: 0,
            size: DEFAULT_CROSSHAIR_SIZE,
            color: Color([1.0; 4]),
        }),
        ..HudState::default()
    }
}

// ---- metrics --------------------------------------------------------------------------------------------

const SIZES: [(u32, u32); 6] = [
    (800, 600),
    (1280, 720),
    (1920, 1080),
    (2560, 1080),
    (3440, 1440),
    (1080, 1920),
];

#[test]
fn a_window_with_no_area_has_no_metrics() {
    assert!(HudMetrics::new(0, 100).is_none());
    assert!(HudMetrics::new(100, 0).is_none());
}

#[test]
fn at_four_to_three_the_canvas_is_the_window_scaled_uniformly() {
    let m = HudMetrics::new(800, 600).unwrap();
    assert_eq!(
        m.area,
        Rect {
            x: 0.0,
            y: 0.0,
            w: 800.0,
            h: 600.0
        }
    );
    assert!((m.scale - 1.25).abs() < 1e-6);
    let p = m.point(640.0, 480.0);
    assert!((p.x - 800.0).abs() < 1e-3 && (p.y - 600.0).abs() < 1e-3);
}

#[test]
fn widescreen_stretches_positions_but_not_sizes() {
    let m = HudMetrics::new(1920, 1080).unwrap();
    assert!((m.scale - 2.25).abs() < 1e-6, "sizes follow the height");
    let p = m.point(5.0, 429.0);
    assert!((p.x - 15.0).abs() < 1e-3, "x follows the width: {p:?}");
    assert!((p.y - 429.0 * 2.25).abs() < 1e-3);
}

#[test]
fn an_ultrawide_window_is_capped_at_21_to_9_and_centred() {
    let m = HudMetrics::new(3440, 1440).unwrap();
    assert!((m.area.w - 1440.0 * 21.0 / 9.0).abs() < 0.01);
    assert!((m.area.x * 2.0 + m.area.w - 3440.0).abs() < 0.01, "centred");
    assert!(
        m.point(0.0, 0.0).x > 0.0,
        "the corners stay off the far edges"
    );
    let narrow = HudMetrics::new(2560, 1080).unwrap();
    assert!(
        (narrow.area.w - 2520.0).abs() < 0.01,
        "2560 x 1080 is wider than 21:9 by a little"
    );
}

#[test]
fn a_portrait_window_keeps_the_width_and_scales_sizes_by_it() {
    let m = HudMetrics::new(1080, 1920).unwrap();
    assert_eq!(m.area.w, 1080.0);
    assert!((m.scale - 1080.0 / 640.0).abs() < 1e-5);
}

#[test]
fn the_hud_stays_inside_the_window_at_every_aspect_ratio() {
    let hud = Hud::new();
    for size in SIZES {
        let frame = draw(&hud, size, &full_state());
        let (w, h) = (size.0 as f32, size.1 as f32);
        for cmd in &frame.cmds {
            if let HudCmd::Image { image, rect, .. } = cmd {
                // The crosshair and damage bands are not anchored to a corner.
                // (An icon may reach a few percent (up to a tenth) past an edge: its picture has a transparent margin and the
                // data places the lives icon at x = -3.)
                let slack = 0.1 * rect.w.max(rect.h);
                let inside = rect.x >= -slack
                    && rect.y >= -slack
                    && rect.x + rect.w <= w + slack
                    && rect.y + rect.h <= h + slack;
                assert!(inside, "{image:?} {rect:?} outside {size:?}");
            }
        }
        assert!(count_of(&frame, HudImage::Health) == 1, "{size:?}");
    }
}

#[test]
fn health_is_in_the_left_corner_and_ammunition_in_the_right_at_every_ratio() {
    let hud = Hud::new();
    for size in SIZES {
        let m = HudMetrics::new(size.0, size.1).unwrap();
        let frame = draw(&hud, size, &full_state());
        let heart = images(&frame, HudImage::Health)[0];
        let ammo = images(&frame, HudImage::Ammo(AmmoIcon::Rockets))[0];
        assert!(heart.x < m.area.x + m.area.w * 0.1, "{size:?}: {heart:?}");
        assert!(heart.y > m.area.h * 0.8, "bottom left: {heart:?}");
        assert!(ammo.x > m.area.x + m.area.w * 0.8, "{size:?}: {ammo:?}");
        assert!(
            ammo.x + ammo.w < m.area.x + m.area.w,
            "icon inside: {ammo:?}"
        );
    }
}

// ---- numbers --------------------------------------------------------------------------------------------

#[test]
fn counts_format_as_plain_decimal_in_a_stack_buffer() {
    let mut buf = [0u8; COUNT_BUF];
    assert_eq!(format_count(0, &mut buf), "0");
    assert_eq!(format_count(12_500, &mut buf), "12500");
    assert_eq!(format_count(-7, &mut buf), "-7");
    assert_eq!(format_count(i64::MAX, &mut buf), "9223372036854775807");
    assert_eq!(format_count(i64::MIN, &mut buf), "-9223372036854775808");
}

#[test]
fn a_vital_shows_its_value_rounded_up_and_limited() {
    assert_eq!(vital_text_value(100.0, 200.0), 100);
    assert_eq!(vital_text_value(0.4, 200.0), 1, "alive shows at least 1");
    assert_eq!(vital_text_value(0.0, 200.0), 0);
    assert_eq!(vital_text_value(-5.0, 200.0), 0);
    assert_eq!(
        vital_text_value(250.0, 200.0),
        200,
        "limited to the maximum"
    );
    assert_eq!(vital_text_value(f32::NAN, 200.0), 0);
    assert_eq!(vital_text_value(10.0, f32::NAN), 0);
}

#[test]
fn a_localization_key_is_stripped_from_a_line() {
    assert_eq!(
        strip_key("TTRS:797DB9D6=OK you need to spin"),
        "OK you need to spin"
    );
    assert_eq!(strip_key("TTRS:a=b=c"), "b=c", "only the first = splits");
    assert_eq!(strip_key("plain"), "plain");
    assert_eq!(strip_key("TTRS:nokey"), "nokey");
}

// ---- bitmap text ----------------------------------------------------------------------------------------

#[test]
fn a_line_is_one_picture_per_visible_glyph_laid_out_by_the_advance() {
    let f = font(HudImage::NumberFont, 8, 10, 9);
    let mut out = HudFrame::default();
    f.draw_line(
        &mut out,
        "12 3",
        Vec2 { x: 100.0, y: 50.0 },
        2.0,
        HAlign::Left,
        Color([1.0; 4]),
    );
    let xs: Vec<f32> = out
        .cmds
        .iter()
        .map(|c| match c {
            HudCmd::Image { rect, .. } => rect.x,
            _ => panic!("only pictures"),
        })
        .collect();
    assert_eq!(
        xs,
        vec![100.0, 118.0, 154.0],
        "the space draws nothing but advances"
    );
    assert_eq!(f.width("12 3"), 36);
    let mut right = HudFrame::default();
    f.draw_line(
        &mut right,
        "12",
        Vec2 { x: 100.0, y: 0.0 },
        1.0,
        HAlign::Right,
        Color([1.0; 4]),
    );
    let HudCmd::Image { rect, .. } = &right.cmds[0] else {
        panic!()
    };
    assert_eq!(
        rect.x, 82.0,
        "a right-aligned line of width 18 starts 18 left of the anchor"
    );
}

#[test]
fn text_wraps_at_spaces_and_a_long_word_keeps_its_own_line() {
    let f = font(HudImage::MessageFont, 6, 8, 7);
    let lines = |text: &str, max: i32| {
        let mut v = Vec::new();
        f.wrap(text, max, |l| v.push(l.to_owned()));
        v
    };
    assert_eq!(lines("aaa bbb ccc", 100), vec!["aaa bbb ccc"]);
    assert_eq!(lines("aaa bbb ccc", 27), vec!["aaa", "bbb", "ccc"]);
    assert_eq!(lines("aaa bbb ccc", 55), vec!["aaa bbb", "ccc"]);
    assert_eq!(
        lines("abcdefghij", 21),
        vec!["abc", "def", "ghi", "j"],
        "a word wider than the box is cut"
    );
    assert_eq!(lines("one\ntwo", 100), vec!["one", "two"]);
    assert_eq!(lines("", 100), vec![""]);
}

#[test]
fn glyph_pictures_use_the_atlas_rectangle() {
    let f = font(HudImage::NumberFont, 8, 10, 9);
    let mut out = HudFrame::default();
    f.draw_line(
        &mut out,
        "A",
        Vec2::default(),
        1.0,
        HAlign::Left,
        Color([1.0; 4]),
    );
    let HudCmd::Image { uv, .. } = &out.cmds[0] else {
        panic!()
    };
    // 'A' is 65: column 1, row 4 of the 16 by 16 grid.
    assert_eq!(
        *uv,
        [16.0 / 256.0, 64.0 / 256.0, 24.0 / 256.0, 74.0 / 256.0]
    );
}

// ---- messages -------------------------------------------------------------------------------------------

#[test]
fn a_line_is_shown_for_its_stay_and_the_next_waits_for_it() {
    let mut log = MessageLog::default();
    log.say(Talker::Netricsa, "first", 2.0);
    log.say(Talker::Player, "second", 1.0);
    assert!(log.shown().is_none(), "nothing before the first update");
    log.update(0.0);
    assert_eq!(log.shown().unwrap().text, "first");
    assert_eq!(log.waiting(), 1);
    log.update(1.9);
    assert_eq!(log.shown().unwrap().text, "first", "still within its stay");
    log.update(0.2);
    assert_eq!(
        log.shown().unwrap().text,
        "second",
        "taken the moment the first ends"
    );
    log.update(1.0);
    assert!(log.shown().is_none() && log.waiting() == 0);
}

#[test]
fn a_line_without_a_stay_gets_the_default_and_an_empty_line_is_ignored() {
    let mut log = MessageLog::default();
    log.say(Talker::Puppet, "hi", 0.0);
    log.say(Talker::Puppet, "   ", 3.0);
    log.say(Talker::Puppet, "TTRS:1=", 3.0);
    log.update(0.0);
    assert_eq!(log.shown().unwrap().stay, DEFAULT_STAY);
    assert_eq!(log.waiting(), 0);
}

#[test]
fn only_the_newest_lines_are_kept_when_too_many_wait() {
    let mut log = MessageLog::default();
    for i in 0..MAX_QUEUED + 4 {
        log.say(Talker::Player, &format!("line {i}"), 1.0);
    }
    assert_eq!(log.waiting(), MAX_QUEUED);
    log.update(0.0);
    assert_eq!(
        log.shown().unwrap().text,
        "line 4",
        "the oldest were dropped"
    );
}

/// T10-196: a crosshair whose picture is not there is still something to aim by.
#[test]
fn a_crosshair_with_no_picture_is_a_plain_cross() {
    let hud = Hud::new();
    let state = HudState {
        crosshair: Some(CrosshairShown {
            index: 3,
            size: DEFAULT_CROSSHAIR_SIZE,
            color: Color([0.2, 1.0, 0.2, 1.0]),
        }),
        ..HudState::default()
    };
    let none = |_: HudImage| None;
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &none,
    };
    let mut out = HudFrame::default();
    hud.draw((1280, 720), &state, &res, &mut out);
    let arms: Vec<Rect> = out
        .cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Quad { rect, color } if *color == Color([0.2, 1.0, 0.2, 1.0]) => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(arms.len(), 4, "four arms in the chosen colour");
    let (cx, cy) = (640.0, 360.0);
    assert!(
        arms.iter()
            .all(|r| (r.x + r.w / 2.0 - cx).abs() < 40.0 && (r.y + r.h / 2.0 - cy).abs() < 40.0)
    );
    // With the picture the picture is drawn, and no arms.
    let mut out = HudFrame::default();
    hud.draw(
        (1280, 720),
        &state,
        &HudResources {
            numbers: None,
            messages: None,
            image_size: &size_of,
        },
        &mut out,
    );
    assert_eq!(images(&out, HudImage::Crosshair(3)).len(), 1);
}

#[test]
fn a_note_shows_at_once_beside_a_running_conversation_and_drops_none_of_its_lines() {
    let mut hud = Hud::new();
    for i in 0..MAX_QUEUED {
        hud.messages
            .say(Talker::Player, &format!("script {i}"), 4.0);
    }
    let state = HudState::default();
    hud.update(0.0, &state);
    hud.note("The game was not saved: disk full", 6.0);
    // Ten more notes in a burst: the script's lines are all still there.
    for i in 0..10 {
        hud.note(&format!("note {i}"), 2.0);
    }
    assert_eq!(
        hud.messages.waiting(),
        MAX_QUEUED - 1,
        "no script line was dropped or delayed"
    );
    assert_eq!(hud.messages.shown().unwrap().text, "script 0");
    assert_eq!(
        hud.shown_note().unwrap().0,
        "note 9",
        "a note shows while the conversation runs"
    );
    hud.update(0.5, &state);
    assert!(hud.shown_note().unwrap().1 > 0.99);
    hud.update(2.0, &state);
    assert!(hud.shown_note().is_none(), "and goes after its own stay");
    assert!(hud.messages.shown().is_some());
    // It is drawn, in a place the conversation does not use.
    hud.note("Game loaded", 2.0);
    hud.update(0.5, &state);
    let size_of = |_| None;
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &size_of,
    };
    let mut out = HudFrame::default();
    hud.draw((640, 480), &state, &res, &mut out);
    assert!(
        out.cmds
            .iter()
            .any(|c| matches!(c, HudCmd::Text { text, .. } if text.contains("Game loaded")))
    );
    // Over a cutscene camera's shot it shows too, as the save text does.
    let camera = HudState {
        visible: false,
        on_camera: true,
        ..HudState::default()
    };
    hud.draw((640, 480), &camera, &res, &mut out);
    assert!(
        out.cmds
            .iter()
            .any(|c| matches!(c, HudCmd::Text { text, .. } if text.contains("Game loaded")))
    );
    hud.reset();
    assert!(hud.shown_note().is_none());
}

#[test]
fn a_line_waits_where_it_is_while_the_sound_is_held_and_goes_on_with_it() {
    let mut log = MessageLog::default();
    log.say(Talker::Player, "first", 2.0);
    log.say(Talker::Player, "second", 2.0);
    log.update(0.0);
    log.update(1.0);
    log.hold(true);
    log.update(30.0);
    assert_eq!(
        log.shown().unwrap().text,
        "first",
        "its voice waits, so it stays"
    );
    assert_eq!(log.shown().unwrap().age, 1.0, "and does not age");
    assert_eq!(log.waiting(), 1, "the next is not taken, nor dropped");
    log.hold(false);
    log.update(0.5);
    assert_eq!(log.shown().unwrap().text, "first");
    log.update(1.0);
    assert_eq!(log.shown().unwrap().text, "second");
}

#[test]
fn a_line_said_in_a_hold_is_shown_only_if_its_voice_was_not_dropped() {
    let mut log = MessageLog::default();
    log.hold(true);
    log.update(1.0);
    log.say(Talker::Netricsa, "old", 3.0);
    log.update(HELD_LINE_STALE + 0.5);
    log.say(Talker::Netricsa, "new", 3.0);
    log.update(1.0);
    assert!(
        log.shown().is_none() && log.waiting() == 0,
        "nothing shows in a hold"
    );
    log.hold(false);
    log.update(0.0);
    assert_eq!(log.shown().unwrap().text, "new");
    assert_eq!(
        log.waiting(),
        0,
        "the one whose voice was dropped after 2 s is gone"
    );
    // A hold that is over before the stale time keeps its line.
    let mut log = MessageLog::default();
    log.hold(true);
    log.say(Talker::Netricsa, "short", 3.0);
    log.update(HELD_LINE_STALE - 0.1);
    log.hold(false);
    log.update(0.0);
    assert_eq!(log.shown().unwrap().text, "short");
}

#[test]
fn a_cleared_conversation_forgets_the_lines_said_in_a_hold_too() {
    let mut log = MessageLog::default();
    log.hold(true);
    log.say(Talker::Netricsa, "gone", 3.0);
    log.clear();
    log.hold(false);
    log.update(0.0);
    assert!(log.shown().is_none());
}

#[test]
fn under_a_screen_the_conversation_ages_and_the_flashes_and_pickups_are_dropped() {
    let mut hud = Hud::new();
    hud.messages.say(Talker::Player, "talk", 2.0);
    hud.messages.update(0.0);
    hud.damage.hit(Edge::Left, 40.0);
    hud.pickup.picked("Health", 5);
    hud.extra_life("EXTRA LIFE!", false);
    hud.under_a_screen(1.0);
    assert_eq!(hud.messages.shown().unwrap().age, 1.0);
    assert!(hud.pickup.shown().is_none());
    assert!(!hud.damage.any(), "no old flash on the way back");
    hud.under_a_screen(1.5);
    assert!(
        hud.messages.shown().is_none(),
        "the line ended with its stay"
    );
    // A line said under the screen is not left to show for its whole stay afterwards.
    hud.messages.say(Talker::Player, "said while reading", 2.0);
    for _ in 0..4 {
        hud.under_a_screen(1.0);
    }
    assert!(hud.messages.shown().is_none() && hud.messages.waiting() == 0);
}

#[test]
fn a_line_fades_in_holds_and_fades_out() {
    let mut log = MessageLog::default();
    log.say(Talker::Player, "x", 3.0);
    log.update(0.0);
    assert_eq!(log.shown().unwrap().opacity(), 0.0);
    log.update(FADE_IN / 2.0);
    assert!((log.shown().unwrap().opacity() - 0.5).abs() < 1e-5);
    log.update(1.0);
    assert_eq!(log.shown().unwrap().opacity(), 1.0);
    log.update(3.0 - FADE_IN / 2.0 - 1.0 - FADE_OUT / 2.0);
    assert!((log.shown().unwrap().opacity() - 0.5).abs() < 1e-4);
}

#[test]
fn picking_up_the_same_item_again_adds_up_and_another_replaces_the_line() {
    let mut line = PickupLine::default();
    assert!(line.shown().is_none());
    line.picked("Shells", 10);
    line.update(1.0);
    line.picked("Shells", 5);
    assert_eq!(line.item(), Some(("Shells", 15)));
    assert_eq!(line.shown().map(|(t, _)| t), Some("Shells 15"));
    line.picked("Health", 25);
    assert_eq!(line.item(), Some(("Health", 25)));
    line.update(PICKUP_STAY + 0.1);
    assert!(line.shown().is_none(), "gone after its stay");
    line.picked("Health", 25);
    assert_eq!(line.item().unwrap().1, 25, "a line that ended starts over");
    line.picked("Key", 0);
    assert_eq!(
        line.shown().map(|(t, _)| t),
        Some("Key"),
        "no amount, no number"
    );
}

// ---- damage edges ---------------------------------------------------------------------------------------

#[test]
fn the_edge_of_a_hit_follows_the_largest_axis_in_the_players_frame() {
    // x right, y up, z ahead.
    assert_eq!(edge_for(Some([0.0, 0.0, 1.0])), Edge::Top, "from ahead");
    assert_eq!(
        edge_for(Some([0.0, 0.0, -1.0])),
        Edge::Bottom,
        "from behind"
    );
    assert_eq!(edge_for(Some([-1.0, 0.0, 0.2])), Edge::Left);
    assert_eq!(edge_for(Some([1.0, 0.1, -0.2])), Edge::Right);
    assert_eq!(edge_for(Some([0.1, 1.0, 0.3])), Edge::Top, "from above");
    assert_eq!(edge_for(Some([0.1, -1.0, 0.3])), Edge::Bottom, "from below");
    assert_eq!(
        edge_for(Some([1.0, 1.0, 0.0])),
        Edge::Top,
        "a tie between x and y goes to y"
    );
    assert_eq!(edge_for(None), Edge::Bottom, "no direction");
    assert_eq!(edge_for(Some([0.0, 0.0, 0.0])), Edge::Bottom);
    assert_eq!(edge_for(Some([f32::NAN, 0.0, 1.0])), Edge::Bottom);
}

#[test]
fn a_flash_runs_from_dark_crimson_to_red_with_the_share_of_health_hit() {
    let small = flash_rgb(1.0);
    let big = flash_rgb(100.0);
    assert!((small[0] - 0x79 as f32 / 255.0).abs() < 0.01);
    assert_eq!(big, [1.0, 0.0, 0.0]);
    assert_eq!(flash_rgb(5000.0), big, "limited to the nominal health");
    assert_eq!(flash_rgb(0.0), flash_rgb(1.0), "at least one point");
    let mid = flash_rgb(50.0);
    assert!(mid[0] > small[0] && mid[0] < big[0]);
}

#[test]
fn a_flash_fades_linearly_over_a_second_and_a_new_hit_restarts_its_edge() {
    let mut f = DamageFlashes::default();
    assert!(!f.any());
    f.hit(Edge::Left, 30.0);
    assert_eq!(f.opacity(Edge::Left), 1.0);
    assert_eq!(f.opacity(Edge::Right), 0.0);
    f.update(FLASH_SECONDS / 2.0);
    assert!((f.opacity(Edge::Left) - 0.5).abs() < 1e-5);
    f.hit(Edge::Left, 30.0);
    assert_eq!(f.opacity(Edge::Left), 1.0, "restarted");
    f.update(FLASH_SECONDS + 0.01);
    assert!(!f.any(), "gone after a second");
}

/// The most commands one frame of the full HUD may hold (`docs/UI_BUDGET.md`): glyphs of the counters and
/// one message line with its shadow dominate.
const MAX_COMMANDS: usize = 400;

// ---- drawing --------------------------------------------------------------------------------------------

#[test]
fn a_hidden_hud_draws_nothing() {
    let mut hud = Hud::new();
    hud.damage.hit(Edge::Top, 50.0);
    hud.messages.say(Talker::Player, "hello", 3.0);
    hud.update(0.5, &full_state());
    let state = HudState {
        visible: false,
        ..full_state()
    };
    assert!(draw(&hud, (1280, 720), &state).is_empty());
}

#[test]
fn health_armor_ammunition_lives_score_and_crosshair_are_drawn() {
    let hud = Hud::new();
    let frame = draw(&hud, (1280, 720), &full_state());
    assert_eq!(count_of(&frame, HudImage::Health), 1);
    assert_eq!(count_of(&frame, HudImage::Armor), 1);
    assert_eq!(count_of(&frame, HudImage::Lives), 1);
    assert_eq!(count_of(&frame, HudImage::Ammo(AmmoIcon::Rockets)), 1);
    let crosshair = images(&frame, HudImage::Crosshair(0));
    assert_eq!(crosshair.len(), 1);
    let c = crosshair[0];
    assert!(
        (c.x + c.w / 2.0 - 640.0).abs() < 0.01 && (c.y + c.h / 2.0 - 360.0).abs() < 0.01,
        "centred: {c:?}"
    );
    // Digits: "150" "80" "24" "3" "1200".
    assert_eq!(count_of(&frame, HudImage::NumberFont), 3 + 2 + 2 + 1 + 4);
}

#[test]
fn armour_is_drawn_only_above_zero_and_ammunition_only_when_there_is_a_weapon_with_some() {
    let hud = Hud::new();
    let state = HudState {
        armor: 0.0,
        ammo: None,
        lives: None,
        crosshair: None,
        ..full_state()
    };
    let frame = draw(&hud, (1280, 720), &state);
    assert_eq!(count_of(&frame, HudImage::Armor), 0);
    assert_eq!(count_of(&frame, HudImage::Ammo(AmmoIcon::Rockets)), 0);
    assert_eq!(count_of(&frame, HudImage::Lives), 0);
    assert_eq!(count_of(&frame, HudImage::Crosshair(0)), 0);
    assert_eq!(count_of(&frame, HudImage::Health), 1);
    let unlimited = HudState {
        ammo: Some(AmmoShown {
            icon: AmmoIcon::Bullets,
            count: None,
        }),
        ..state
    };
    let frame = draw(&hud, (1280, 720), &unlimited);
    assert_eq!(
        count_of(&frame, HudImage::Ammo(AmmoIcon::Bullets)),
        1,
        "the icon alone"
    );
}

/// T10-201: with another kind of ammunition in the left hand the grenades stand beside it, not under its icon; else where the
/// original has them.
#[test]
fn the_grenades_make_room_for_the_left_hand_s_ammunition() {
    let hud = Hud::new();
    let (numbers, messages) = (
        font(HudImage::NumberFont, 8, 10, 9),
        font(HudImage::MessageFont, 6, 8, 7),
    );
    let res = HudResources {
        numbers: Some(&numbers),
        messages: Some(&messages),
        image_size: &size_of,
    };
    for (window, scale) in [((1280, 720), 1.0), ((640, 480), 1.0), ((2400, 1080), 0.7)] {
        let m = HudMetrics::new(window.0, window.1)
            .unwrap()
            .with_user_scale(scale);
        let with = |left_ammo| {
            let state = HudState {
                grenades: Some(12),
                left_ammo,
                ..full_state()
            };
            let mut out = HudFrame::default();
            hud.draw_in(&m, &state, &res, &mut out);
            out
        };
        let alone = images(&with(None), HudImage::Grenade)[0];
        let frame = with(Some(AmmoShown {
            icon: AmmoIcon::Bullets,
            count: Some(500),
        }));
        let grenade = images(&frame, HudImage::Grenade)[0];
        // The numbers end as far apart as those of the two hands: the last digits of 24, 500 and 12, drawn in this order.
        let digits = images(&frame, HudImage::NumberFont);
        let end = |back: usize| {
            let r = digits[digits.len() - back];
            r.x + r.w
        };
        let (right, left, bombs) = (end(6), end(3), end(1));
        assert!(
            (right - left - (left - bombs)).abs() < 1.0 && right > left,
            "{window:?}: {right} {left} {bombs}"
        );
        assert!(grenade.x < alone.x && (grenade.y - alone.y).abs() < 0.01);
    }
}

#[test]
fn the_hand_grenades_are_counted_only_while_there_is_one() {
    let hud = Hud::new();
    let with = |grenades| {
        let state = HudState {
            grenades,
            ..full_state()
        };
        let frame = draw(&hud, (1280, 720), &state);
        let digits = count_of(&frame, HudImage::NumberFont);
        (count_of(&frame, HudImage::Grenade), digits)
    };
    let (_, without) = with(None);
    assert_eq!(with(Some(0)), (0, without));
    assert_eq!(with(Some(12)), (1, without + 2));
}

/// The width of the fills of the first bar of `frame` (the health bar: the armour is absent).
fn fill_widths(frame: &HudFrame) -> Vec<f32> {
    images(frame, HudImage::BarFillTile)
        .iter()
        .map(|r| r.w)
        .collect()
}

/// T10-042 and T10-080: the parts of a bar in the original's places, in canvas units from the bar's start: the holder's
/// front piece (10), then the fill and the frame over 120 less the rounded end. The harness's pictures are 8 texels
/// wide, so 4 units at the bar's stretch: a usable length of 116.
#[test]
fn a_bar_has_the_originals_parts_at_their_places() {
    let hud = Hud::new();
    let window = (1920, 1080);
    let m = HudMetrics::new(window.0, window.1).unwrap();
    let draw_at = |health| {
        let state = HudState {
            health,
            armor: 0.0,
            ..HudState::default()
        };
        draw(&hud, window, &state)
    };
    let frame = draw_at(50.0);
    let start = images(&frame, HudImage::BarHolderTile)[0];
    let at = |frame: &HudFrame, image| {
        let r = images(frame, image)[0];
        ((r.x - start.x) / m.scale, r.w / m.scale)
    };
    let near = |got: (f32, f32), want: (f32, f32)| {
        assert!(
            (got.0 - want.0).abs() < 0.01 && (got.1 - want.1).abs() < 0.01,
            "{got:?} {want:?}"
        );
    };
    near(at(&frame, HudImage::BarHolderTile), (0.0, 10.0));
    near(at(&frame, HudImage::BarHolder), (10.0, 4.0));
    near(at(&frame, HudImage::BarFillTile), (10.0, 58.0));
    near(at(&frame, HudImage::BarFillBoxCorner), (68.0, 4.0));
    near(at(&frame, HudImage::BarTile), (10.0, 116.0));
    near(at(&frame, HudImage::BarCorner), (126.0, 4.0));
    assert_eq!(count_of(&frame, HudImage::BarFillCorner), 0, "not full");
    assert_eq!(count_of(&frame, HudImage::BarFillTile2), 0);
    // The highlight covers the upper half: raised by half its own height.
    let gloss = images(&frame, HudImage::BarHighlight)[0];
    assert!((gloss.y - (start.y - gloss.h / 2.0)).abs() < 0.01);
    // Past half of the maximum the first fill has its rounded end and the second is 2 units short of its share.
    let frame = draw_at(150.0);
    near(at(&frame, HudImage::BarFillCorner), (126.0, 4.0));
    assert_eq!(count_of(&frame, HudImage::BarFillBoxCorner), 0);
    near(at(&frame, HudImage::BarFillTile2), (10.0, 56.0));
    near(at(&frame, HudImage::BarFillCorner2), (66.0, 2.0));
}

/// The original's health is a whole number: the bar is as full as the number beside it says.
#[test]
fn a_bar_shows_the_whole_number_of_its_text() {
    let hud = Hud::new();
    let fill = |health| {
        let state = HudState {
            health,
            armor: 0.0,
            ..HudState::default()
        };
        fill_widths(&draw(&hud, (1280, 720), &state))
    };
    assert_eq!(fill(49.2), fill(50.0));
    assert!(!fill(0.4).is_empty());
}

#[test]
fn the_bars_follow_the_value_in_two_halves() {
    let hud = Hud::new();
    let at = |health: f32| {
        let state = HudState {
            health,
            armor: 0.0,
            ..HudState::default()
        };
        fill_widths(&draw(&hud, (1280, 720), &state))
    };
    // The bar's 120 less its rounded end, a 4 unit picture here.
    let full_half = 116.0 * HudMetrics::new(1280, 720).unwrap().scale;
    assert!(at(0.0).is_empty(), "no fill at 0");
    let w = at(50.0);
    assert_eq!(w.len(), 1);
    assert!(
        (w[0] - full_half / 2.0).abs() < 0.01,
        "half of the first bar at a quarter of 200: {w:?}"
    );
    let w = at(100.0);
    assert!(
        (w[0] - full_half).abs() < 0.01 && w.len() == 1,
        "the first bar is full at half of the maximum"
    );
    let w = at(150.0);
    assert_eq!(w.len(), 1);
    let second = |health| {
        let state = HudState {
            health,
            armor: 0.0,
            ..HudState::default()
        };
        let frame = draw(&hud, (1280, 720), &state);
        images(&frame, HudImage::BarFillTile2).first().map(|r| r.w)
    };
    let scale = HudMetrics::new(1280, 720).unwrap().scale;
    assert_eq!(second(100.0), None, "the second bar starts over 100");
    assert!((second(150.0).unwrap() - (full_half / 2.0 - 2.0 * scale)).abs() < 0.01);
    assert!((second(200.0).unwrap() - (full_half - 2.0 * scale)).abs() < 0.01);
}

/// T10-080: the box behind a conversation line is its text's rectangle with 5 canvas units at each side and 2 below.
#[test]
fn the_conversation_box_is_the_text_rectangle_and_its_margins() {
    use super::textfx::{FxFont, TextFx};
    let mut hud = Hud::new();
    hud.set_effects(super::TextEffects {
        player: Some(TextFx {
            timing: [0.0, 2.0, 0.0],
            position: (320.0, 386.0),
            box_width: 400.0,
            font: FxFont::Messages,
            scale: 1.0,
            color: [1.0; 4],
            shadow: [0.0, 0.0, 0.0, 1.0],
            background: [0.0, 0.0, 0.0, 0.5],
            parts: Vec::new(),
            letters: Vec::new(),
        }),
        ..super::TextEffects::default()
    });
    hud.messages.say(Talker::Player, "ab", 3.0);
    let state = HudState::default();
    hud.update(0.016, &state);
    let frame = draw(&hud, (640, 480), &state);
    let boxes: Vec<Rect> = frame
        .cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Quad { rect, color } if color.0 == [0.0, 0.0, 0.0, 0.5] => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(boxes.len(), 1);
    // The harness's message font: glyphs 7 apart, lines 8 high.
    let want = Rect {
        x: 320.0 - 7.0 - 5.0,
        y: 386.0 - 4.0,
        w: 14.0 + 10.0,
        h: 8.0 + 2.0,
    };
    assert_eq!(boxes[0], want);
}

#[test]
fn a_changed_number_shakes_and_then_settles() {
    let mut hud = Hud::new();
    let mut state = HudState::default();
    hud.update(0.016, &state);
    let still = draw(&hud, (1280, 720), &state);
    state.health = 80.0;
    hud.update(0.016, &state);
    hud.update(0.016, &state);
    let shaking = draw(&hud, (1280, 720), &state);
    let digit_x = |f: &HudFrame| match f.cmds.iter().find(|c| {
        matches!(
            c,
            HudCmd::Image {
                image: HudImage::NumberFont,
                ..
            }
        )
    }) {
        Some(HudCmd::Image { rect, .. }) => (rect.x, rect.y),
        _ => panic!("no digit"),
    };
    assert_ne!(
        digit_x(&still),
        digit_x(&shaking),
        "the number moved when it changed"
    );
    for _ in 0..200 {
        hud.update(0.016, &state);
    }
    let settled = draw(&hud, (1280, 720), &state);
    state.health = 80.0;
    let again = draw(&hud, (1280, 720), &state);
    assert_eq!(
        digit_x(&settled),
        digit_x(&again),
        "no shake without a change"
    );
}

#[test]
fn the_first_value_seen_does_not_shake() {
    let mut hud = Hud::new();
    let state = full_state();
    hud.update(0.0, &state);
    let a = draw(&hud, (1280, 720), &state);
    hud.update(5.0, &state);
    let b = draw(&hud, (1280, 720), &state);
    assert_eq!(a, b);
}

#[test]
fn a_damage_flash_draws_a_band_and_an_arrow_on_its_edge_and_fades() {
    let mut hud = Hud::new();
    let state = HudState::default();
    hud.damage.hit(Edge::Left, 40.0);
    let frame = draw(&hud, (1280, 720), &state);
    let band = images(&frame, HudImage::DamageSide);
    assert_eq!(band.len(), 1);
    assert_eq!(band[0].x, 0.0, "the left band reaches the window's edge");
    let m = HudMetrics::new(1280, 720).unwrap();
    assert!((band[0].w - m.len(BAND_WIDTH)).abs() < 0.5 || band[0].w >= m.len(BAND_WIDTH));
    assert_eq!(images(&frame, HudImage::ArrowSide).len(), 1);
    let alpha = |f: &HudFrame| match f.cmds.iter().find(|c| {
        matches!(
            c,
            HudCmd::Image {
                image: HudImage::DamageSide,
                ..
            }
        )
    }) {
        Some(HudCmd::Image { tint, .. }) => tint.0[3],
        _ => panic!(),
    };
    let a0 = alpha(&frame);
    hud.update(0.5, &state);
    let a1 = alpha(&draw(&hud, (1280, 720), &state));
    assert!(a0 > a1 && a1 > 0.0, "{a0} {a1}");
    hud.update(1.0, &state);
    assert!(images(&draw(&hud, (1280, 720), &state), HudImage::DamageSide).is_empty());
    // The right edge mirrors the picture.
    hud.damage.hit(Edge::Right, 40.0);
    let frame = draw(&hud, (1280, 720), &state);
    let Some(HudCmd::Image { uv, .. }) = frame.cmds.iter().find(|c| {
        matches!(
            c,
            HudCmd::Image {
                image: HudImage::DamageSide,
                ..
            }
        )
    }) else {
        panic!()
    };
    assert!(uv[0] > uv[2], "mirrored: {uv:?}");
}

#[test]
fn a_message_is_drawn_centred_in_its_box_and_hides_when_over() {
    let mut hud = Hud::new();
    let state = HudState::default();
    hud.messages
        .say(Talker::Netricsa, "TTRS:1=Find three coins", 2.0);
    hud.update(0.0, &state);
    hud.update(0.5, &state);
    let frame = draw(&hud, (1280, 720), &state);
    let glyphs = count_of(&frame, HudImage::MessageFont);
    assert_eq!(
        glyphs,
        2 * "Find three coins".chars().filter(|c| *c != ' ').count(),
        "text and its shadow"
    );
    let xs: Vec<f32> = images(&frame, HudImage::MessageFont)
        .iter()
        .map(|r| r.x)
        .collect();
    let (lo, hi) = (
        xs.iter().cloned().fold(f32::MAX, f32::min),
        xs.iter().cloned().fold(f32::MIN, f32::max),
    );
    assert!(
        ((lo + hi) / 2.0 - 640.0).abs() < 40.0,
        "centred on the window: {lo} {hi}"
    );
    hud.update(2.0, &state);
    assert_eq!(
        count_of(&draw(&hud, (1280, 720), &state), HudImage::MessageFont),
        0
    );
}

#[test]
fn the_pickup_line_shows_name_and_amount() {
    let mut hud = Hud::new();
    let state = HudState::default();
    hud.pickup.picked("Shells", 10);
    hud.update(0.5, &state);
    let frame = draw(&hud, (1280, 720), &state);
    assert_eq!(
        count_of(&frame, HudImage::MessageFont),
        2 * "Shells10".len(),
        "name, amount, and shadows"
    );
    // No text in the fallback font and none that owns a string: a warm frame allocates nothing.
    assert!(frame.cmds.iter().all(|c| !matches!(c, HudCmd::Text { .. })));
}

#[test]
fn a_full_pickup_reads_the_name_and_the_word_and_leaves_the_sum_alone() {
    let mut line = PickupLine::default();
    line.picked("Shells", 20);
    line.update(0.5);
    line.full("Shells", "full");
    assert_eq!(line.shown_age(), Some(("Shells full", 0.0)), "restarts");
    // The next pickup of the same item adds to the earlier amount, as the original's memory of it is untouched.
    line.picked("Shells", 20);
    assert_eq!(line.item(), Some(("Shells", 40)));
    // A line that ended is shown again by a full pickup.
    let mut idle = PickupLine::default();
    assert_eq!(idle.shown(), None);
    idle.full("Health", "full");
    assert_eq!(idle.shown().map(|(text, _)| text), Some("Health full"));
}

#[test]
fn without_fonts_counters_and_messages_use_the_fallback_text() {
    let mut hud = Hud::new();
    let state = full_state();
    hud.messages.say(Talker::Player, "hello", 3.0);
    hud.update(0.0, &state);
    hud.update(0.5, &state);
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &size_of,
    };
    let mut out = HudFrame::default();
    hud.draw((1280, 720), &state, &res, &mut out);
    let texts: Vec<String> = out
        .cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Text { text, .. } => Some(text.to_string()),
            _ => None,
        })
        .collect();
    for want in ["150", "80", "24", "3", "1200", "hello"] {
        assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
    }
}

#[test]
fn a_picture_that_did_not_load_is_not_drawn_and_the_rest_is() {
    let hud = Hud::new();
    let none = |image: HudImage| match image {
        HudImage::Health => None,
        other => size_of(other),
    };
    let numbers = font(HudImage::NumberFont, 8, 10, 9);
    let res = HudResources {
        numbers: Some(&numbers),
        messages: None,
        image_size: &none,
    };
    let mut out = HudFrame::default();
    hud.draw((1280, 720), &full_state(), &res, &mut out);
    assert_eq!(count_of(&out, HudImage::Health), 0);
    assert_eq!(count_of(&out, HudImage::Armor), 1);
}

#[test]
fn drawing_again_reuses_the_frame_and_allocates_no_more() {
    let mut hud = Hud::new();
    let state = full_state();
    hud.messages
        .say(Talker::Player, "some words for a line", 30.0);
    hud.damage.hit(Edge::Top, 20.0);
    let numbers = font(HudImage::NumberFont, 8, 10, 9);
    let messages = font(HudImage::MessageFont, 6, 8, 7);
    let res = HudResources {
        numbers: Some(&numbers),
        messages: Some(&messages),
        image_size: &size_of,
    };
    let mut out = HudFrame::default();
    // Warm up: the message fades in, so the first frames hold fewer commands than the steady state.
    for _ in 0..40 {
        hud.update(0.016, &state);
        hud.draw((1280, 720), &state, &res, &mut out);
    }
    let capacity = out.cmds.capacity();
    assert!(
        out.cmds.len() <= MAX_COMMANDS,
        "{} commands exceed the budget of {MAX_COMMANDS}",
        out.cmds.len()
    );
    assert!(
        out.cmds.iter().all(|c| !matches!(c, HudCmd::Text { .. })),
        "bitmap text only: no owned strings"
    );
    for _ in 0..500 {
        hud.update(0.016, &state);
        hud.draw((1280, 720), &state, &res, &mut out);
        assert_eq!(
            out.cmds.capacity(),
            capacity,
            "the frame does not keep growing"
        );
    }
}

#[test]
fn reset_forgets_lines_flashes_and_shakes() {
    let mut hud = Hud::new();
    let state = full_state();
    hud.messages.say(Talker::Player, "x", 3.0);
    hud.pickup.picked("Health", 5);
    hud.damage.hit(Edge::Top, 5.0);
    hud.update(0.1, &state);
    hud.reset();
    let frame = draw(&hud, (1280, 720), &state);
    assert_eq!(count_of(&frame, HudImage::MessageFont), 0);
    assert_eq!(count_of(&frame, HudImage::DamageFlat), 0);
}

// ---- the weapon list ------------------------------------------------------------------------------------

#[test]
fn the_weapon_list_has_a_numbered_column_per_key_and_a_frame_per_owned_weapon() {
    let mut columns = [[None; 2]; WEAPON_COLUMNS];
    let weapon = |weapon, usable, ammo| {
        Some(ListedWeapon {
            weapon,
            usable,
            ammo,
        })
    };
    columns[1] = [weapon(1, true, None), weapon(12, true, None)];
    columns[2] = [weapon(2, false, Some(0.0)), None];
    let state = HudState {
        weapons: Some(WeaponListShown {
            columns,
            selected: 12,
            pressed: Some(2),
            vertical: None,
        }),
        ..HudState::default()
    };
    let frame = draw(&Hud::new(), (640, 480), &state);
    // Nine number strips (two ends each) and three weapon frames.
    assert_eq!(count_of(&frame, HudImage::WeaponNumberTile), 9);
    assert_eq!(count_of(&frame, HudImage::WeaponNumberCorner), 18);
    assert_eq!(count_of(&frame, HudImage::WeaponBarTile), 3);
    assert_eq!(count_of(&frame, HudImage::WeaponNumberTileGlow), 1);
    assert_eq!(count_of(&frame, HudImage::WeaponBarTileGlow), 1);
    assert_eq!(count_of(&frame, HudImage::WeaponNoAmmo), 1);
    assert_eq!(count_of(&frame, HudImage::WeaponQuantityFill), 0);
    // The strips start at (40, 5) and step by 59; the second row of column 2 carries the glow.
    let strips = images(&frame, HudImage::WeaponNumberTile);
    assert!((strips[1].x - strips[0].x - 59.0).abs() < 0.01);
    let glow = images(&frame, HudImage::WeaponBarTileGlow)[0];
    let frames = images(&frame, HudImage::WeaponBarTile);
    assert!((glow.y + glow.h / 2.0 - (frames[1].y + frames[1].h / 2.0)).abs() < 0.01);
    // The weapon that cannot fire is grey.
    let grey = frame.cmds.iter().any(|c| {
        matches!(c, HudCmd::Image { image: HudImage::WeaponIcon(2), tint, .. } if tint.0[0] < 0.6)
    });
    assert!(grey);
    // Without the list nothing of it is drawn.
    let bare = draw(&Hud::new(), (640, 480), &HudState::default());
    assert_eq!(count_of(&bare, HudImage::WeaponNumberTile), 0);
}

#[test]
fn the_weapon_list_stays_centred_and_unstretched_on_a_wide_screen() {
    let state = HudState {
        weapons: Some(WeaponListShown {
            columns: [[None; 2]; WEAPON_COLUMNS],
            selected: 0,
            pressed: None,
            vertical: None,
        }),
        ..HudState::default()
    };
    let narrow = images(
        &draw(&Hud::new(), (640, 480), &state),
        HudImage::WeaponNumberTile,
    );
    let wide = images(
        &draw(&Hud::new(), (960, 480), &state),
        HudImage::WeaponNumberTile,
    );
    for (a, b) in narrow.iter().zip(&wide) {
        assert!((b.x - a.x - 160.0).abs() < 0.01);
        assert!((b.w - a.w).abs() < 0.01);
    }
}

#[test]
fn the_vertical_weapon_list_stacks_one_frame_per_weapon_strongest_at_the_bottom() {
    let weapon = |weapon, usable, ammo| {
        Some(ListedWeapon {
            weapon,
            usable,
            ammo,
        })
    };
    let mut rows = [None; VERTICAL_ROWS];
    rows[0] = weapon(6, true, Some(0.5));
    rows[1] = weapon(2, false, Some(0.0));
    rows[2] = weapon(12, true, None);
    let state = HudState {
        weapons: Some(WeaponListShown {
            columns: [[None; 2]; WEAPON_COLUMNS],
            selected: 12,
            pressed: Some(3),
            vertical: Some(rows),
        }),
        ..HudState::default()
    };
    let frame = draw(&Hud::new(), (640, 480), &state);
    // No numbers, three frames, one glow, a gauge for the two weapons with ammunition.
    assert_eq!(count_of(&frame, HudImage::WeaponNumberTile), 0);
    assert_eq!(count_of(&frame, HudImage::WeaponNumberTileGlow), 0);
    let frames = images(&frame, HudImage::WeaponBarTile);
    assert_eq!(frames.len(), 3);
    assert_eq!(count_of(&frame, HudImage::WeaponBarTileGlow), 1);
    assert_eq!(count_of(&frame, HudImage::WeaponQuantityBack), 2);
    assert_eq!(count_of(&frame, HudImage::WeaponNoAmmo), 1);
    assert_eq!(count_of(&frame, HudImage::WeaponQuantityFill), 1);
    // The first row is the lowest, each next one a frame's height higher, and the column is centred on y = 220.
    assert!(frames[0].y > frames[1].y && frames[1].y > frames[2].y);
    assert!((frames[0].y - frames[1].y - frames[0].h).abs() < 0.01);
    let middle = frames[1].y + frames[1].h / 2.0;
    assert!((middle - 220.0).abs() < 0.01, "{middle}");
    // It is 80 units wide and its centre is at x = 580.
    let centre = frames[0].x + frames[0].w / 2.0;
    assert!((centre - 580.0).abs() < 0.01, "{centre}");
    // The chosen weapon (the third) carries the glow.
    let glow = images(&frame, HudImage::WeaponBarTileGlow)[0];
    assert!((glow.y + glow.h / 2.0 - (frames[2].y + frames[2].h / 2.0)).abs() < 0.01);
}

#[test]
fn the_vertical_weapon_list_keeps_to_the_right_edge_of_a_wide_screen() {
    let mut rows = [None; VERTICAL_ROWS];
    rows[0] = Some(ListedWeapon {
        weapon: 0,
        usable: true,
        ammo: None,
    });
    let state = HudState {
        weapons: Some(WeaponListShown {
            columns: [[None; 2]; WEAPON_COLUMNS],
            selected: 0,
            pressed: None,
            vertical: Some(rows),
        }),
        ..HudState::default()
    };
    let at = |size| images(&draw(&Hud::new(), size, &state), HudImage::WeaponBarTile)[0];
    let narrow = at((640, 480));
    let wide = at((960, 480));
    // 580 of 640 of the area's width: the extra width of the screen is spread, not added on the left.
    assert!((wide.x + wide.w / 2.0 - 580.0 / 640.0 * 960.0).abs() < 0.5);
    assert!((wide.w - narrow.w).abs() < 0.01);
}

#[test]
fn the_air_bar_is_drawn_while_there_is_one_and_turns_red_as_it_empties() {
    let hud = Hud::new();
    let with = |air| {
        let state = HudState {
            air,
            ..HudState::default()
        };
        draw(&hud, (1280, 720), &state)
    };
    assert_eq!(count_of(&with(None), HudImage::Oxygen), 0);
    let fills = |air: f32| {
        let frame = with(Some(air));
        assert_eq!(count_of(&frame, HudImage::Oxygen), 1);
        let health = count_of(&with(None), HudImage::BarFillTile);
        count_of(&frame, HudImage::BarFillTile) - health
    };
    assert_eq!((fills(1.0), fills(0.5), fills(0.0)), (1, 1, 0));
    let green = gradient(&AIR_GRADIENT, 1.0);
    let red = gradient(&AIR_GRADIENT, 0.1);
    assert!(green[1] > 0.9 && green[0] < 0.2, "{green:?}");
    assert!(red[0] > 0.9 && red[1] < 0.1, "{red:?}");
}

/// T10-039: the frozen element is the frost picture and one bar of the freezing ratio; the time element is the
/// clock, a bar of the time left and the seconds, and sits under the air element when both show.
#[test]
fn the_frozen_and_time_bars_are_drawn_and_the_time_stacks_under_the_air() {
    let hud = Hud::new();
    let with = |freezing: f32, air: Option<f32>, timer: Option<TimerShown>| {
        let state = HudState {
            freezing,
            air,
            timer,
            ..HudState::default()
        };
        draw(&hud, (1280, 720), &state)
    };
    let timer = Some(TimerShown {
        left: 15.0,
        total: 60.0,
    });
    let base = with(0.0, None, None);
    assert_eq!(count_of(&base, HudImage::Frost), 0);
    assert_eq!(count_of(&base, HudImage::Clock), 0);

    let frozen = with(0.5, None, None);
    assert_eq!(count_of(&frozen, HudImage::Frost), 1);
    let fill_of =
        |f: &HudFrame| count_of(f, HudImage::BarFillTile) - count_of(&base, HudImage::BarFillTile);
    assert_eq!(fill_of(&frozen), 1);

    let time = with(0.0, None, timer);
    assert_eq!(count_of(&time, HudImage::Clock), 1);
    assert_eq!(fill_of(&time), 1);
    // A quarter of the bar is filled: the fill is a quarter of the 200-unit bar less its 4-unit end (720 / 480 scale 1.5).
    let widths = fill_widths(&time);
    assert!(
        (widths[widths.len() - 1] - 196.0 * 0.25 * 1.5).abs() < 0.5,
        "{widths:?}"
    );
    // The seconds are drawn in the number font.
    assert!(count_of(&time, HudImage::NumberFont) > count_of(&base, HudImage::NumberFont));

    let both = with(0.0, Some(1.0), timer);
    let (air, clock) = (
        images(&both, HudImage::Oxygen)[0],
        images(&both, HudImage::Clock)[0],
    );
    assert!(
        clock.y > air.y,
        "the time element sits under the air element"
    );
    let alone = images(&time, HudImage::Clock)[0];
    assert!(clock.y > alone.y);
}

/// T10-055: the counter element is its picture, a bar of count over target and the count as text, and it sits under
/// the frozen element when both show.
#[test]
fn the_counter_is_drawn_and_stacks_under_the_frost() {
    let hud = Hud::new();
    let with = |freezing: f32, counter: Option<CounterShown>| {
        let state = HudState {
            freezing,
            counter,
            ..HudState::default()
        };
        draw(&hud, (1280, 720), &state)
    };
    let counter = Some(CounterShown {
        count: 3,
        target: 12,
    });
    let base = with(0.0, None);
    assert_eq!(count_of(&base, HudImage::Counter), 0);
    let shown = with(0.0, counter);
    assert_eq!(count_of(&shown, HudImage::Counter), 1);
    let widths = fill_widths(&shown);
    assert!(
        (widths[widths.len() - 1] - 196.0 * 0.25 * 1.5).abs() < 0.5,
        "{widths:?}"
    );
    assert!(count_of(&shown, HudImage::NumberFont) > count_of(&base, HudImage::NumberFont));
    let both = with(0.5, counter);
    assert!(images(&both, HudImage::Counter)[0].y > images(&both, HudImage::Frost)[0].y);
    assert!(images(&both, HudImage::Counter)[0].y > images(&shown, HudImage::Counter)[0].y);
}

// ---- the vehicle element (T09-230) -----------------------------------------------------------------------

/// While the player rides, the vehicle element shows the ride's picture in the right bottom corner and one bar of
/// its health growing leftwards from it; his health and armour are gone.
#[test]
fn a_ride_shows_its_own_element_in_place_of_health_and_armour() {
    let riding = HudState {
        vehicle: Some(VehicleShown {
            health: 25.0,
            max_health: 100.0,
            icon: 1,
        }),
        ..full_state()
    };
    let frame = draw(&Hud::new(), (640, 480), &riding);
    assert_eq!(count_of(&frame, HudImage::Health), 0);
    assert_eq!(count_of(&frame, HudImage::Armor), 0);
    let icon = images(&frame, HudImage::Vehicle(1));
    assert_eq!(icon.len(), 1);
    assert!((icon[0].x - 570.5).abs() < 1e-3 && (icon[0].y - 430.0).abs() < 1e-3);
    // The fill: a quarter of 120 units less the 4-unit end, at the bar's right end (it ends at 420 + 39.98 + 120), mirrored.
    let fill: Vec<_> = frame
        .cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Image {
                image: HudImage::BarFillTile,
                rect,
                uv,
                ..
            } => Some((*rect, *uv)),
            _ => None,
        })
        .collect();
    assert_eq!(fill.len(), 1);
    let (rect, uv) = fill[0];
    assert!((rect.w - 29.0).abs() < 1e-3, "{rect:?}");
    assert!(
        (rect.x + rect.w - (420.0 + 39.982 + 120.0)).abs() < 1e-2,
        "{rect:?}"
    );
    assert!(uv[0] > uv[2], "mirrored: {uv:?}");
    // On foot the health is back and the element is gone.
    let walking = draw(&Hud::new(), (640, 480), &full_state());
    assert_eq!(count_of(&walking, HudImage::Health), 1);
    assert_eq!(count_of(&walking, HudImage::Vehicle(1)), 0);
}

// ---- the vehicle ammunition element (T09-246) ------------------------------------------------------------

/// A ride with a shot count shows the ride's ammunition picture at (565, 380) and the count, one glyph a digit; a
/// ride without a limit, or on foot, shows none, and a ride without a picture shows the count alone.
#[test]
fn a_ride_with_shots_shows_its_ammunition_element() {
    let ride = |ammo| HudState {
        vehicle: Some(VehicleShown {
            health: 25.0,
            max_health: 100.0,
            icon: 1,
        }),
        vehicle_ammo: ammo,
        ..full_state()
    };
    let hud = Hud::new();
    let glyphs = |s: &HudState| count_of(&draw(&hud, (640, 480), s), HudImage::NumberFont);
    let none = ride(None);
    let twelve = ride(Some(VehicleAmmoShown {
        count: 12,
        icon: Some(0),
    }));
    let frame = draw(&hud, (640, 480), &twelve);
    let icon = images(&frame, HudImage::RideAmmo(0));
    assert_eq!(icon.len(), 1);
    assert!((icon[0].x - 565.0).abs() < 1e-3 && (icon[0].y - 380.0).abs() < 1e-3);
    assert_eq!(glyphs(&twelve), glyphs(&none) + 2);
    // Empty is still shown: a count of 0 is not "no limit".
    let empty = ride(Some(VehicleAmmoShown {
        count: 0,
        icon: Some(0),
    }));
    assert_eq!(glyphs(&empty), glyphs(&none) + 1);
    // No picture named: the count alone.
    let bare = ride(Some(VehicleAmmoShown {
        count: 6,
        icon: None,
    }));
    let frame = draw(&hud, (640, 480), &bare);
    assert_eq!(count_of(&frame, HudImage::RideAmmo(0)), 0);
    assert_eq!(glyphs(&bare), glyphs(&none) + 1);
    assert_eq!(
        count_of(&draw(&hud, (640, 480), &none), HudImage::RideAmmo(0)),
        0
    );
}

/// T10-048: the overlays draw the game's fonts where they loaded and the fallback text where not; the boss's
/// element has its bar, and the power-ups stack in the original's order.
#[test]
fn the_overlays_use_the_games_fonts() {
    let m = HudMetrics::new(640, 480).expect("a window");
    let none = |_: HudImage| None;
    let bare = HudResources {
        numbers: None,
        messages: None,
        image_size: &none,
    };
    let mut out = HudFrame::default();
    overlays::action_prompt(&m, &bare, &mut out, "Press E to enter");
    assert!(matches!(&out.cmds[..], [HudCmd::Text { text, .. }] if text == "Press E to enter"));

    let font = BitmapFont::new(
        HudImage::MessageFont,
        (64, 64),
        vec![GlyphRect {
            x: 0,
            y: 0,
            w: 8,
            h: 8,
            x_offset: 0,
            advance: 8,
        }],
        Vec::new(),
        8,
    )
    .expect("a font");
    let size = |_: HudImage| Some((64, 64));
    let res = HudResources {
        numbers: Some(&font),
        messages: Some(&font),
        image_size: &size,
    };
    out.clear();
    overlays::respawn_prompt(&m, &res, &mut out, "Fire");
    assert!(matches!(out.cmds[0], HudCmd::Quad { .. }));
    assert_eq!(out.cmds.len(), 9, "the box, four glyphs and their shadows");
    assert!(out.cmds.iter().all(|c| !matches!(c, HudCmd::Text { .. })));

    // T10-044: the game-over text is one box and two lines.
    out.clear();
    overlays::game_over(&m, &res, &mut out, "Go", "Esc");
    assert!(matches!(out.cmds[0], HudCmd::Quad { .. }));
    assert_eq!(
        out.cmds.len(),
        1 + 2 * 5,
        "the box, five glyphs and their shadows"
    );

    out.clear();
    overlays::boss(&m, &res, &mut out, "Kwongo", 0.5, Some(3), None);
    let images = |image| {
        out.cmds
            .iter()
            .filter(|c| matches!(c, HudCmd::Image { image: i, .. } if *i == image))
            .count()
    };
    assert_eq!(images(HudImage::BarFillTile), 1);
    assert_eq!(images(HudImage::MessageFont), 12, "six letters and shadows");
    assert_eq!(images(HudImage::BossIcon(3)), 1, "the boss's own picture");

    // T10-039: the name `cecil` stands for none, and a boss without a picture draws none.
    out.clear();
    overlays::boss(&m, &res, &mut out, "cecil", 1.0, None, None);
    assert!(out.cmds.iter().all(|c| !matches!(
        c,
        HudCmd::Image {
            image: HudImage::MessageFont,
            ..
        }
    )));
    assert!(out.cmds.iter().all(|c| !matches!(
        c,
        HudCmd::Image {
            image: HudImage::BossIcon(_),
            ..
        }
    )));
    out.clear();
    overlays::boss(&m, &res, &mut out, "Kwongo", 0.5, Some(3), None);

    out.clear();
    let power = |index| PowerUpShown {
        index,
        left: 30.0,
        duration: 60.0,
    };
    overlays::power_ups(&m, &res, &mut out, &[power(1), power(3)]);
    let icons: Vec<(HudImage, f32)> = out
        .cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Image {
                image: image @ HudImage::PowerUp(_),
                rect,
                ..
            } => Some((*image, rect.y)),
            _ => None,
        })
        .collect();
    assert_eq!(icons[0].0, HudImage::PowerUp(3), "damage before speed");
    assert_eq!(icons[1].0, HudImage::PowerUp(1));
    assert!(icons[1].1 > icons[0].1);
}

#[test]
fn the_damage_arrow_sits_in_the_middle_of_the_band() {
    let mut hud = Hud::new();
    let state = HudState::default();
    hud.damage.hit(Edge::Left, 40.0);
    let frame = draw(&hud, (1280, 720), &state);
    let m = HudMetrics::new(1280, 720).unwrap();
    let arrow = images(&frame, HudImage::ArrowSide)[0];
    // Centred 100 canvas units in from the edge (the middle of the 200 unit band), not at the edge.
    let centre = arrow.x + arrow.w / 2.0;
    let middle = m.point(BAND_WIDTH / 2.0, 0.0).x;
    assert!(
        (centre - middle).abs() < 0.1 * middle,
        "{centre} against {middle}"
    );
}

#[test]
fn the_same_item_again_restarts_the_effect_from_its_appearing_time_at_most() {
    let mut line = PickupLine::default();
    line.set_timing(2.9, 1.2);
    line.picked("Shells", 10);
    line.update(2.0);
    // Two seconds after the last pickup, the effect restarts 1.2 seconds in (not from its beginning).
    line.picked("Shells", 5);
    assert!((line.shown_age().unwrap().1 - 1.2).abs() < 1e-5);
    line.update(0.5);
    // Half a second after the last pickup: 0.5 seconds in.
    line.picked("Shells", 5);
    assert!((line.shown_age().unwrap().1 - 0.5).abs() < 1e-5);
    // Another item starts from the beginning.
    line.picked("Health", 25);
    assert_eq!(line.shown_age().unwrap().1, 0.0);
    // The line lasts the effect's own time.
    line.update(2.8);
    assert!(line.shown().is_some());
    line.update(0.2);
    assert!(line.shown().is_none());
}

fn fade_out_effect() -> TextFx {
    use super::textfx::{Curve, CurveKind, FxFont, Part, PartKind};
    let down = Curve {
        kind: CurveKind::Step,
        points: vec![(0.0, 1.0), (1.0, 0.0)],
        x_stretch: 1.0,
        y_stretch: 1.0,
    };
    TextFx {
        timing: [0.0, 1.0, 1.0],
        position: (320.0, 300.0),
        box_width: 400.0,
        font: FxFont::Messages,
        scale: 0.2,
        color: [1.0; 4],
        shadow: [0.0, 0.0, 0.0, 1.0],
        background: [0.0; 4],
        letters: Vec::new(),
        parts: vec![Part {
            kind: PartKind::Blend {
                from: [1.0, 1.0, 1.0, 0.0],
                to: [1.0; 4],
            },
            curves: [
                Curve::constant(1.0),
                Curve::constant(1.0),
                down,
                Curve::constant(1.0),
            ],
        }],
    }
}

#[test]
fn the_pickup_line_follows_its_text_effect_and_is_gone_at_its_end() {
    let mut hud = Hud::new();
    let state = HudState::default();
    hud.set_effects(TextEffects {
        pickup: Some(fade_out_effect()),
        ..TextEffects::default()
    });
    hud.pickup.picked("Shells", 10);
    hud.update(1.0, &state);
    let tint_of = |h: &Hud| {
        draw(h, (1280, 720), &state)
            .cmds
            .iter()
            .rev()
            .find_map(|c| match c {
                HudCmd::Image {
                    image: HudImage::MessageFont,
                    tint,
                    ..
                } => Some(tint.0[3]),
                _ => None,
            })
    };
    // Held: fully opaque, in the messages' font (the effect file's).
    assert_eq!(tint_of(&hud), Some(1.0));
    hud.update(0.5, &state);
    let half = tint_of(&hud).unwrap();
    assert!((half - 0.5).abs() < 1e-4, "{half}");
    hud.update(0.6, &state);
    assert_eq!(tint_of(&hud), None, "after the effect's 2 seconds");
}

#[test]
fn a_conversation_line_without_effects_neither_fades_nor_moves() {
    let mut fx = fade_out_effect();
    fx.parts.clear();
    let mut hud = Hud::new();
    let state = HudState::default();
    hud.set_effects(TextEffects {
        player: Some(fx),
        ..TextEffects::default()
    });
    hud.messages.say(Talker::Player, "hello", 5.0);
    hud.update(0.0, &state);
    hud.update(0.01, &state);
    let early = draw(&hud, (1280, 720), &state);
    hud.update(4.0, &state);
    let late = draw(&hud, (1280, 720), &state);
    // Fully opaque from the first moment to the last, as the stand-in fade would not be.
    for frame in [&early, &late] {
        assert!(frame.cmds.iter().any(|c| matches!(
            c,
            HudCmd::Image { image: HudImage::MessageFont, tint, .. } if tint.0[3] == 1.0
        )));
    }
}

/// T09-582: over a cutscene camera's shot the conversation line is drawn and nothing else.
#[test]
fn a_cutscene_camera_shows_the_conversation_line_only() {
    let numbers = |_: HudImage| Some((64, 64));
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &numbers,
    };
    let state = |visible, on_camera| HudState {
        visible,
        on_camera,
        lives: Some(3),
        ..HudState::default()
    };
    let drawn = |hud: &Hud, state: &HudState| {
        let mut out = HudFrame::default();
        hud.draw((1280, 720), state, &res, &mut out);
        out.cmds.len()
    };
    let mut hud = Hud::new();
    assert_eq!(drawn(&hud, &state(false, true)), 0, "nobody speaks");
    hud.messages.say(Talker::Netricsa, "Watch the plane", 4.0);
    hud.update(0.0, &state(false, true));
    hud.update(0.5, &state(false, true));
    let line = drawn(&hud, &state(false, true));
    assert!(line > 0, "the line is drawn over the shot");
    assert_eq!(drawn(&hud, &state(false, false)), 0, "no player is playing");
    assert!(
        drawn(&hud, &state(true, false)) > line,
        "the rest is the player's"
    );
    hud.messages.clear();
    hud.pickup.picked("Shells", 10);
    hud.update(0.5, &state(false, true));
    assert_eq!(
        drawn(&hud, &state(false, true)),
        0,
        "no pickup line on a camera"
    );
}

#[test]
fn the_extra_life_message_is_drawn_by_its_own_effect_until_it_ends() {
    use super::textfx::{FxFont, TextFx};
    let mut hud = Hud::new();
    hud.set_effects(super::TextEffects {
        extra_life: Some(TextFx {
            timing: [0.5, 1.5, 1.0],
            position: (320.0, 200.0),
            box_width: 400.0,
            font: FxFont::Numbers,
            scale: 0.5,
            color: [1.0; 4],
            shadow: [0.0, 0.0, 0.0, 1.0],
            background: [0.0; 4],
            parts: Vec::new(),
            letters: Vec::new(),
        }),
        ..Default::default()
    });
    let state = HudState::default();
    let size_of = |_| None;
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &size_of,
    };
    let says = |hud: &Hud| {
        let mut out = HudFrame::default();
        hud.draw((640, 480), &state, &res, &mut out);
        out.cmds
            .iter()
            .any(|c| matches!(c, HudCmd::Text { text, .. } if text.contains("EXTRA")))
    };
    assert!(!says(&hud));
    hud.extra_life("EXTRA LIFE!", false);
    assert!(says(&hud));
    assert_eq!(hud.pickup.shown(), None, "not the pickup line");
    hud.update(2.5, &state);
    assert!(says(&hud), "still up within the effect's three seconds");
    hud.update(1.0, &state);
    assert!(!says(&hud));
    hud.extra_life("EXTRA LIFE!", false);
    hud.reset();
    assert!(!says(&hud));
}

#[test]
fn the_saving_text_shows_for_one_second_after_a_save() {
    let mut hud = Hud::new();
    let state = HudState::default();
    let size_of = |_| None;
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &size_of,
    };
    let says = |hud: &Hud| {
        let mut out = HudFrame::default();
        hud.draw((640, 480), &state, &res, &mut out);
        out.cmds
            .iter()
            .any(|c| matches!(c, HudCmd::Text { text, .. } if text.contains("Saving")))
    };
    assert!(!says(&hud));
    hud.saving("Saving...");
    assert!(says(&hud));
    hud.update(0.9, &state);
    assert!(says(&hud));
    hud.update(0.2, &state);
    assert!(!says(&hud), "gone after a second");
    hud.saving("Saving...");
    hud.reset();
    assert!(!says(&hud));
}

/// T10-160: the elements the data flags "render on camera" show over a cutscene camera's shot: the save message and
/// the Invisibility power-up, besides the conversation line.
#[test]
fn a_cutscene_camera_shows_the_saving_text_and_only_the_invisibility_power_up() {
    let size_of = |_| Some((64, 64));
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &size_of,
    };
    let state = HudState {
        visible: false,
        on_camera: true,
        ..HudState::default()
    };
    let mut hud = Hud::new();
    hud.saving("Saving...");
    let mut out = HudFrame::default();
    hud.draw((640, 480), &state, &res, &mut out);
    assert!(
        out.cmds
            .iter()
            .any(|c| matches!(c, HudCmd::Text { text, .. } if text.contains("Saving")))
    );

    let m = HudMetrics::new(640, 480).unwrap();
    let power = |index| overlays::PowerUpShown {
        index,
        left: 10.0,
        duration: 30.0,
    };
    let mut over_shot = HudFrame::default();
    overlays::power_ups_on_camera(&m, &res, &mut over_shot, &[power(0), power(6)]);
    let mut alone = HudFrame::default();
    overlays::power_ups(&m, &res, &mut alone, &[power(6)]);
    assert!(!alone.cmds.is_empty());
    assert_eq!(over_shot, alone);
    over_shot.clear();
    overlays::power_ups_on_camera(&m, &res, &mut over_shot, &[power(0)]);
    assert!(over_shot.cmds.is_empty());
}

/// T10-160: the ammunition numbers do not shake when they change, as the health and the score do.
#[test]
fn the_ammunition_number_does_not_shake() {
    let size_of = |_| None;
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &size_of,
    };
    let state = |count| HudState {
        ammo: Some(AmmoShown {
            icon: AmmoIcon::Bullets,
            count: Some(count),
        }),
        ..HudState::default()
    };
    let place = |hud: &Hud| {
        let mut out = HudFrame::default();
        hud.draw((640, 480), &state(99), &res, &mut out);
        out.cmds.iter().find_map(|c| match c {
            HudCmd::Text { pos, text, .. } if text == "99" => Some(*pos),
            _ => None,
        })
    };
    let mut hud = Hud::new();
    hud.update(0.0, &state(100));
    let still = place(&hud);
    assert!(still.is_some());
    hud.update(0.1, &state(99));
    hud.update(0.05, &state(99));
    assert_eq!(place(&hud), still);
}

#[test]
fn reduced_flashing_softens_the_damage_flash_and_the_default_does_not() {
    let mut f = DamageFlashes::default();
    f.hit(Edge::Top, 50.0);
    assert!((f.opacity(Edge::Top) - 1.0).abs() < 1e-6);
    f.set_strength(0.25);
    assert!((f.opacity(Edge::Top) - 0.25).abs() < 1e-6);
    f.set_strength(f32::NAN);
    assert!((f.opacity(Edge::Top) - 1.0).abs() < 1e-6);
}

#[test]
fn with_flashes_limited_a_fourth_hit_within_a_second_starts_no_flash() {
    let mut f = DamageFlashes::default();
    f.set_limit(true);
    for edge in [Edge::Top, Edge::Bottom, Edge::Left] {
        f.hit(edge, 10.0);
    }
    f.hit(Edge::Right, 10.0);
    assert_eq!(f.opacity(Edge::Right), 0.0);
    f.update(1.1);
    f.hit(Edge::Right, 10.0);
    assert!(f.opacity(Edge::Right) > 0.0);
}

#[test]
fn an_added_life_counts_up_late_and_pulses_the_lives_icon_and_a_scored_one_the_score() {
    let mut hud = Hud::new();
    let state = HudState::default();
    assert_eq!(hud.lives_shown(3), 3);
    assert_eq!(hud.lives_stretch(), 1.0);
    hud.extra_life("EXTRA LIFE!", false);
    assert_eq!(
        hud.lives_shown(3),
        2,
        "one lower until the delay has passed"
    );
    hud.update(1.4, &state);
    assert_eq!(hud.lives_shown(3), 2);
    assert_eq!(hud.lives_stretch(), 1.0);
    hud.update(0.45, &state);
    assert_eq!(hud.lives_shown(3), 3);
    // 1.85 s: 0.35 s into the 0.7 s pulse, the top of the half sine.
    assert!(
        (hud.lives_stretch() - 1.6).abs() < 1e-3,
        "{}",
        hud.lives_stretch()
    );
    assert_eq!(
        hud.points_stretch(),
        1.0,
        "a pickup does not pulse the score"
    );
    hud.update(0.5, &state);
    assert_eq!(hud.lives_stretch(), 1.0, "the pulse is over");
    hud.extra_life("EXTRA LIFE!", true);
    hud.update(0.3, &state);
    assert!(
        (hud.points_stretch() - 1.6).abs() < 1e-3,
        "{}",
        hud.points_stretch()
    );
    hud.update(0.4, &state);
    assert_eq!(hud.points_stretch(), 1.0);
    hud.extra_life("EXTRA LIFE!", true);
    hud.reset();
    assert_eq!(hud.lives_shown(3), 3);
}

/// T06-012b: the conversation lines are the game's subtitles, so they follow the player's subtitle size and box.
#[test]
fn a_conversation_line_follows_the_players_subtitle_size_and_box() {
    use crate::accessibility::{SubtitleBackground, SubtitleSize};
    let messages = font(HudImage::MessageFont, 8, 8, 8);
    let size = |_: HudImage| Some((64, 64));
    let res = HudResources {
        numbers: None,
        messages: Some(&messages),
        image_size: &size,
    };
    // The look of the line when the player changed nothing, and with other choices.
    let drawn = |settings: &AccessibilitySettings| {
        let mut hud = Hud::new();
        hud.set_subtitle_style(settings.subtitle_style([1.0; 3]));
        hud.messages.say(Talker::Netricsa, "Watch out", 4.0);
        let state = HudState {
            visible: false,
            on_camera: true,
            ..HudState::default()
        };
        hud.update(0.0, &state);
        hud.update(1.0, &state);
        let mut out = HudFrame::default();
        hud.draw((1280, 720), &state, &res, &mut out);
        let glyph = out.cmds.iter().find_map(|c| match c {
            HudCmd::Image {
                image: HudImage::MessageFont,
                rect,
                ..
            } => Some(rect.w),
            _ => None,
        });
        let boxes: Vec<f32> = out
            .cmds
            .iter()
            .filter_map(|c| match c {
                HudCmd::Quad { color, .. } => Some(color.0[3]),
                _ => None,
            })
            .collect();
        (glyph.expect("the line is drawn"), boxes)
    };
    let default = AccessibilitySettings::default();
    let (normal, boxes) = drawn(&default);
    assert!(
        boxes.is_empty(),
        "without an effect file there is no box of its own"
    );

    let mut large = default;
    large.subtitle_size = SubtitleSize::Large;
    let (bigger, _) = drawn(&large);
    assert!(
        (bigger / normal - 1.3).abs() < 0.01,
        "{bigger} against {normal}"
    );
    large.subtitle_size = SubtitleSize::Small;
    let (smaller, _) = drawn(&large);
    assert!((smaller / normal - 0.8).abs() < 0.01);

    let mut solid = default;
    solid.subtitle_background = SubtitleBackground::Opaque;
    let (same, boxes) = drawn(&solid);
    assert!((same - normal).abs() < 1e-3);
    assert_eq!(boxes, [1.0], "one solid box behind the lines");
    let mut contrast = default;
    contrast.high_contrast = true;
    assert_eq!(
        drawn(&contrast).1,
        [1.0],
        "high contrast forces a solid box"
    );
}

/// T10-223: at the largest sizes a long conversation line has more lines than fit below its place: it moves up, and its letters
/// are made smaller only when the whole screen is too low for it.
#[test]
fn a_long_conversation_line_in_the_largest_letters_stays_on_the_screen() {
    use crate::accessibility::{AccessibilitySettings, SubtitleSize};
    let messages = font(HudImage::MessageFont, 24, 48, 80);
    let size = |_: HudImage| Some((64, 64));
    let res = HudResources {
        numbers: None,
        messages: Some(&messages),
        image_size: &size,
    };
    let drawn = |text: &str, subtitle_size, text_scale| {
        let settings = AccessibilitySettings {
            subtitle_size,
            text_scale,
            ..Default::default()
        };
        let mut hud = Hud::new();
        hud.set_subtitle_style(settings.subtitle_style([1.0; 3]));
        hud.messages.say(Talker::Netricsa, text, 4.0);
        let state = HudState {
            visible: false,
            on_camera: true,
            ..HudState::default()
        };
        hud.update(0.0, &state);
        hud.update(1.0, &state);
        let mut out = HudFrame::default();
        hud.draw((1280, 720), &state, &res, &mut out);
        let letters = out.cmds.iter().filter_map(|c| match c {
            HudCmd::Image {
                image: HudImage::MessageFont,
                rect,
                ..
            } => Some(*rect),
            _ => None,
        });
        letters.fold((f32::MAX, f32::MIN, 0.0), |(top, bottom, _), r| {
            (r.y.min(top), (r.y + r.h).max(bottom), r.h)
        })
    };
    let short = drawn("Watch out", SubtitleSize::ExtraLarge, 2.0);
    let usual = drawn("Watch out", SubtitleSize::Medium, 1.0);
    assert!(
        (short.2 / usual.2 - 3.4).abs() < 0.02,
        "{short:?} {usual:?}"
    );
    for words in [12, 60] {
        let text = "word ".repeat(words);
        let (top, bottom, height) = drawn(text.trim(), SubtitleSize::ExtraLarge, 2.0);
        assert!(top >= 0.0 && bottom <= 720.0, "{words}: {top} to {bottom}");
        assert_eq!(height < short.2, words == 60, "{words}: {height}");
    }
}

#[test]
fn the_conversation_box_keeps_the_files_own_unless_the_player_chose_otherwise() {
    let own = Some([0.0, 0.0, 0.0, 0.47]);
    let style = |background_alpha| SubtitleStyle {
        size_factor: 1.0,
        background_alpha,
        text: [1.0; 3],
    };
    assert_eq!(
        conversation_box(own, &style(0.6)),
        own,
        "translucent: the original's look"
    );
    assert_eq!(conversation_box(None, &style(0.6)), None);
    assert_eq!(
        conversation_box(own, &style(0.0)),
        None,
        "none: no box at all"
    );
    assert_eq!(
        conversation_box(own, &style(1.0)),
        Some([0.0, 0.0, 0.0, 1.0])
    );
    assert_eq!(
        conversation_box(None, &style(1.0)),
        Some([0.0, 0.0, 0.0, 1.0])
    );
}

/// The boss bar's fill and holder colours and the fill's width, for health `ratio` and the given flash.
fn boss_bar(ratio: f32, flash: Option<f32>) -> ([f32; 4], [f32; 4], f32) {
    let m = HudMetrics::new(640, 480).expect("a window");
    let size = |_: HudImage| Some((64, 64));
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &size,
    };
    let mut out = HudFrame::default();
    overlays::boss(&m, &res, &mut out, "cecil", ratio, None, flash);
    let of = |wanted| {
        out.cmds
            .iter()
            .find_map(|c| match c {
                HudCmd::Image {
                    image, rect, tint, ..
                } if *image == wanted => Some((tint.0, rect.w)),
                _ => None,
            })
            .expect("the bar's part")
    };
    let (fill, width) = of(HudImage::BarFillTile);
    (fill, of(HudImage::BarHolder).0, width)
}

/// T10-056: an invulnerable boss's fill switches between two greys, each for a quarter of a second.
#[test]
fn an_invulnerable_bosss_bar_flashes() {
    let grey = |v: u8| {
        let c = f32::from(v) / 255.0;
        [c, c, c, 1.0]
    };
    let (usual, holder, _) = boss_bar(0.5, None);
    assert_ne!(usual, grey(0xDF));
    let mut hud = Hud::new();
    assert_eq!(hud.boss_flash(false), None);
    let mut fill_after = |dt: f32| {
        hud.update(dt, &HudState::default());
        let (fill, held, _) = boss_bar(0.5, hud.boss_flash(true));
        assert_eq!(held, holder, "only the fill flashes");
        fill
    };
    assert_eq!(fill_after(0.1), grey(0xDF));
    assert_eq!(fill_after(0.2), grey(0x7F));
    assert_eq!(fill_after(0.25), grey(0xDF));
}

/// T10-056: the bar is full a little above the health's share of 1/1.04, so a dying boss keeps a sliver.
#[test]
fn the_boss_bar_keeps_a_floor_above_the_health() {
    let full = boss_bar(1.0, None).2;
    let share = |ratio| boss_bar(ratio, None).2 / full;
    assert!(
        (share(0.5) - (0.5 / 1.04 + 0.04)).abs() < 1e-3,
        "{}",
        share(0.5)
    );
    assert!((share(0.001) - (0.001 / 1.04 + 0.04)).abs() < 1e-3);
}

/// T10-154: a way point's distance stands with its middle on the marker's point.
#[test]
fn a_way_point_s_distance_is_centred_on_its_point() {
    let numbers = font(HudImage::NumberFont, 10, 20, 12);
    let res = HudResources {
        numbers: Some(&numbers),
        messages: None,
        image_size: &size_of,
    };
    let m = HudMetrics::new(1280, 720).unwrap();
    let mut out = HudFrame::default();
    let at = Vec2 { x: 640.0, y: 360.0 };
    overlays::distance(&m, &res, &mut out, 57, at, Color([1.0; 4]));
    // The second half of the glyphs is the text itself, the first its shadow.
    let rects: Vec<Rect> = out
        .cmds
        .iter()
        .filter_map(|cmd| match cmd {
            HudCmd::Image { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    let text = &rects[rects.len() / 2..];
    assert!(!text.is_empty());
    let (top, bottom) = text.iter().fold((f32::MAX, f32::MIN), |(a, b), r| {
        (a.min(r.y), b.max(r.y + r.h))
    });
    assert!(top < at.y && bottom > at.y, "{top} to {bottom}");
}

#[test]
fn choosing_the_left_weapon_is_written_by_its_effect_while_it_lasts() {
    use super::textfx::{FxFont, TextFx};
    let mut hud = Hud::new();
    hud.set_effects(super::TextEffects {
        choose_left: Some(TextFx {
            timing: [0.0, 60.0, 0.0],
            position: (320.0, 200.0),
            box_width: 400.0,
            font: FxFont::Numbers,
            scale: 0.5,
            color: [1.0; 4],
            shadow: [0.0, 0.0, 0.0, 1.0],
            background: [0.0; 4],
            parts: Vec::new(),
            letters: Vec::new(),
        }),
        ..Default::default()
    });
    let state = HudState::default();
    let size_of = |_| None;
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &size_of,
    };
    let says = |hud: &Hud| {
        let mut frame = HudFrame::default();
        hud.draw((640, 480), &state, &res, &mut frame);
        frame
            .cmds
            .iter()
            .any(|c| matches!(c, HudCmd::Text { text, .. } if text.contains("Choose")))
    };
    assert!(!says(&hud));
    hud.set_choosing_left(true);
    hud.update(0.5, &state);
    assert!(says(&hud));
    hud.set_choosing_left(false);
    assert!(!says(&hud));
}

/// T09-892: the sprint switch says what it was set to, for three seconds, in the line of the left weapon's choice.
#[test]
fn the_sprint_switch_says_what_it_was_set_to() {
    let mut hud = Hud::new();
    hud.set_effects(super::TextEffects {
        choose_left: Some(super::textfx::TextFx {
            timing: [0.0, 60.0, 0.0],
            position: (320.0, 200.0),
            box_width: 400.0,
            font: super::textfx::FxFont::Numbers,
            scale: 0.5,
            color: [1.0; 4],
            shadow: [0.0, 0.0, 0.0, 1.0],
            background: [0.0; 4],
            parts: Vec::new(),
            letters: Vec::new(),
        }),
        ..Default::default()
    });
    let state = HudState::default();
    let size_of = |_| None;
    let res = HudResources {
        numbers: None,
        messages: None,
        image_size: &size_of,
    };
    let said = |hud: &Hud| {
        let mut frame = HudFrame::default();
        hud.draw((640, 480), &state, &res, &mut frame);
        let of = |c: &HudCmd| match c {
            HudCmd::Text { text, .. } if text.contains("Sprint") || text.contains("Choose") => {
                Some(text.to_string())
            }
            _ => None,
        };
        let mut lines: Vec<String> = frame.cmds.iter().filter_map(of).collect();
        lines.dedup();
        lines
    };
    assert!(said(&hud).is_empty());
    hud.set_choosing_left(true);
    hud.update(0.5, &state);
    hud.sprint_always(true);
    assert_eq!(said(&hud), ["Sprint always: ON"]);
    hud.update(1.0, &state);
    hud.sprint_always(false);
    assert_eq!(said(&hud), ["Sprint always: OFF"]);
    hud.update(2.9, &state);
    assert_eq!(said(&hud), ["Sprint always: OFF"]);
    hud.update(0.2, &state);
    assert_eq!(said(&hud), ["Choose left weapon"]);
    // T10-196: in the player's language (the app puts its words in).
    hud.set_hand_labels("Linke Waffe waehlen", "Dauersprint: AUS", "Dauersprint: AN");
    let said_now = |hud: &Hud| {
        let mut frame = HudFrame::default();
        hud.draw((640, 480), &state, &res, &mut frame);
        frame
            .cmds
            .iter()
            .filter_map(|c| match c {
                HudCmd::Text { text, .. }
                    if text.contains("waehlen") || text.contains("sprint") =>
                {
                    Some(text.to_string())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(said_now(&hud), ["Linke Waffe waehlen"]);
    hud.sprint_always(true);
    assert_eq!(said_now(&hud), ["Dauersprint: AN"]);
}

#[test]
fn a_smaller_boss_bar_stays_in_the_middle() {
    let numbers = font(HudImage::NumberFont, 8, 10, 9);
    let messages = font(HudImage::MessageFont, 6, 8, 7);
    let res = HudResources {
        numbers: Some(&numbers),
        messages: Some(&messages),
        image_size: &size_of,
    };
    let middle = |user: f32| {
        let m = HudMetrics::new(1280, 960).unwrap().with_user_scale(user);
        let mut out = HudFrame::default();
        overlays::boss(&m, &res, &mut out, "Cecil", 0.5, None, None);
        let parts = images(&out, HudImage::BarHolderTile);
        let left = parts.iter().map(|r| r.x).fold(f32::MAX, f32::min);
        let right = parts.iter().map(|r| r.x + r.w).fold(f32::MIN, f32::max);
        (left + right) / 2.0
    };
    let (full, half) = (middle(1.0) - 640.0, middle(0.5) - 640.0);
    assert!((half - full / 2.0).abs() < 0.5, "{full} {half}");
}

/// T10-161: the frost's sprites keep their places, come in from the edges as the ratio rises and whiten with it.
#[test]
fn the_frost_grows_in_from_the_edges() {
    let m = HudMetrics::new(1920, 1080).unwrap();
    let frost = |ratio: f32| {
        let mut out = HudFrame::default();
        crate::hud::damage::draw_frost(&m, &mut out, ratio);
        out.cmds
            .iter()
            .map(|c| match c {
                HudCmd::Image {
                    image: HudImage::FrostSprite,
                    rect,
                    tint,
                    ..
                } => (*rect, tint.0[3]),
                other => panic!("not frost: {other:?}"),
            })
            .collect::<Vec<_>>()
    };
    assert!(frost(0.0).is_empty());
    // Below the gradient's first key nothing shows yet.
    assert!(frost(0.19).is_empty());

    let middle = |r: &Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let low = frost(0.4);
    let full = frost(1.0);
    assert!(!low.is_empty() && low.len() < full.len() && full.len() <= 300);
    // At 0.4 a sprite shows only where its threshold is under 0.21: at least 316 canvas units from the middle.
    for (rect, alpha) in &low {
        let (x, y) = middle(rect);
        let (dx, dy) = ((x / 1920.0 - 0.5) * 640.0, (y / 1080.0 - 0.5) * 480.0);
        assert!(dx.hypot(dy) > 315.0, "{dx} {dy}");
        assert!(*alpha > 0.0 && *alpha < 0.27, "{alpha}");
        assert!((rect.w - rect.h).abs() < 1e-3 && rect.w >= m.len(80.0) - 1e-3);
        // The same place at the higher ratio, larger or equal and whiter.
        assert!(full.iter().any(|(r, a)| {
            let (fx, fy) = middle(r);
            (fx - x).abs() < 0.01 && (fy - y).abs() < 0.01 && r.w >= rect.w && a >= alpha
        }));
    }
    assert!(full.iter().any(|(_, a)| *a >= 1.0));
    assert_eq!(frost(0.4), low);
}

/// T10-162: one running height for the stacked elements: it carries over between places (`hud-classes.md` 8).
#[test]
fn the_stacked_elements_share_one_running_height() {
    let m = HudMetrics::new(640, 480).unwrap();
    let hud = Hud::new();
    let numbers = font(HudImage::NumberFont, 8, 10, 9);
    let res = HudResources {
        numbers: Some(&numbers),
        messages: None,
        image_size: &size_of,
    };
    let draw = |state: &HudState, powers: &[PowerUpShown]| {
        let mut out = HudFrame::default();
        let extras = StackExtras {
            boss: None,
            power_ups: powers,
        };
        hud.draw_in_with(&m, state, &extras, &res, &mut out);
        out
    };
    let top = |frame: &HudFrame, image| images(frame, image)[0].y;
    let power = |index| PowerUpShown {
        index,
        left: 10.0,
        duration: 20.0,
    };
    let clock = Some(TimerShown {
        left: 5.0,
        total: 10.0,
    });
    let plain = full_state();
    let air = HudState {
        air: Some(0.5),
        timer: clock,
        ..full_state()
    };
    // The clock under the air bar, but at its own place once the frost bar is drawn between them.
    let alone = draw(
        &HudState {
            timer: clock,
            ..full_state()
        },
        &[],
    );
    assert!(top(&draw(&air, &[]), HudImage::Clock) > top(&alone, HudImage::Clock));
    let frozen = HudState {
        freezing: 0.5,
        ..air.clone()
    };
    assert_eq!(
        top(&draw(&frozen, &[]), HudImage::Clock),
        top(&alone, HudImage::Clock)
    );
    // The first power-up stays, the second drops by the air bar too.
    let dry = draw(&plain, &[power(0), power(2)]);
    let wet = draw(
        &HudState {
            air: Some(0.5),
            ..full_state()
        },
        &[power(0), power(2)],
    );
    let (first, second) = (HudImage::PowerUp(0), HudImage::PowerUp(2));
    assert_eq!(top(&wet, first), top(&dry, first));
    assert!(top(&wet, second) > top(&dry, second));
}

#[test]
fn the_text_size_grows_letters_only_and_a_high_dpi_floor_lifts_small_ones() {
    let plain = HudMetrics::new(640, 480).expect("a window");
    let big = plain.with_text_scale(2.0);
    assert_eq!(big.len(10.0), plain.len(10.0), "places and sizes stay");
    assert_eq!(
        big.font_px(0.2, 40, big.text),
        2.0 * plain.font_px(0.2, 40, 1.0)
    );
    let floored = plain.with_min_text(24.0);
    assert_eq!(floored.font_px(0.2, 40, 1.0) * 40.0, 24.0);
    assert_eq!(floored.font_px(2.0, 40, 1.0), plain.font_px(2.0, 40, 1.0));
    assert_eq!(plain.with_text_scale(f32::NAN), plain);
    // A smaller HUD moves its elements in and keeps both.
    let small = plain.with_user_scale(0.5);
    let small = small.with_text_scale(2.0).with_min_text(24.0);
    let element = small.anchored((0.0, HUD_H));
    assert_eq!((element.text, element.min_text_px), (2.0, 24.0));

    let height = |m: &HudMetrics| {
        let mut out = HudFrame::default();
        let res = HudResources {
            image_size: &size_of,
            numbers: None,
            messages: None,
        };
        overlays::action_prompt(m, &res, &mut out, "Open");
        match out.cmds.first() {
            Some(HudCmd::Text { px, .. }) => *px,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(height(&big), 2.0 * height(&plain));
}

#[test]
fn a_menu_line_grows_by_no_more_than_its_row_has_room_for() {
    let mut out = HudFrame::default();
    assert_eq!(out.menu_line(40.0), (40.0, 0.0), "as authored by default");
    out.text_scale = 1.2;
    let (height, up) = out.menu_line(40.0);
    assert!((height - 48.0).abs() < 1e-3 && (up - 4.0).abs() < 1e-3);
    out.text_scale = 2.0;
    assert_eq!(out.menu_line(40.0).0, 50.0);
    out.min_text = 60.0;
    assert_eq!(out.menu_line(40.0).0, 60.0);
}

#[test]
fn the_health_bar_and_the_air_take_the_status_colours_and_the_default_keeps_its_own() {
    let palette = StatusPalette::safe();
    let [low, middle, full] = AIR_GRADIENT.map(|(at, _)| at);
    for (at, color) in [
        (low, palette.danger),
        (middle, palette.caution),
        (full, palette.good),
    ] {
        let shown = air_color(Some(palette), at);
        assert!(
            shown.iter().zip(color).all(|(a, b)| (a - b).abs() < 1e-5),
            "{shown:?} {color:?}"
        );
        assert_eq!(shown[3], gradient(&AIR_GRADIENT, at)[3]);
        assert_eq!(air_color(None, at), gradient(&AIR_GRADIENT, at));
    }
    let bar = HEALTH.bar.expect("a bar");
    for (share, color) in [
        (1.0, palette.good),
        (0.4, palette.caution),
        (0.1, palette.danger),
    ] {
        let shown = status_bar(&bar, palette, share);
        assert_eq!(shown.phase1[..3], color);
        assert_eq!(shown.holder[..3], color);
        assert_eq!(shown.phase1[3], bar.phase1[3]);
        assert_eq!(shown.phase2, bar.phase2);
    }
}

/// The uv rectangles of the glyphs `text` is drawn with by `font`, one per visible glyph.
fn uvs_of(font: &BitmapFont, text: &str) -> Vec<[f32; 4]> {
    let mut out = HudFrame::default();
    font.draw_line(
        &mut out,
        text,
        Vec2 { x: 0.0, y: 0.0 },
        1.0,
        HAlign::Left,
        Color([1.0; 4]),
    );
    out.cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Image { uv, .. } => Some(*uv),
            _ => None,
        })
        .collect()
}

/// T10-169: a player's name in a script the font lacks is readable or at least shown as what it is not, not a row of holes.
#[test]
fn a_letter_the_font_lacks_is_drawn_as_its_plain_letter_or_a_question_mark() {
    let f = font(HudImage::MessageFont, 6, 8, 7);
    let one = |text: &str| uvs_of(&f, text);
    let (s, q, z) = (one("S")[0], one("?")[0], one("z")[0]);
    assert_ne!(s, q);
    // An accent is dropped, a Greek letter is written in Latin ones, a quote and a space are plain ones.
    assert_eq!(one("Ś"), [s]);
    assert_eq!(one("ż"), [z]);
    assert_eq!(one("Σ"), [s]);
    assert_eq!(one("\u{2019}"), one("'"));
    // A script with nothing for it is a question mark each: the name has as many places as letters.
    assert_eq!(one("字字a").len(), 3);
    assert_eq!(one("字"), [q]);
    assert_eq!(f.width("Σ字"), f.width("S?"));
    // A control character and a joiner show nothing of their own (glyph 0 here is a dot, blank in the real fonts).
    assert_eq!(one("\u{7}")[0], one("\u{200D}")[0]);
    assert_ne!(one("\u{7}")[0], q);
    // A letter the font has is drawn as it is.
    assert_eq!(one("S"), [s]);
}

/// T10-220: the small font of a game without its patches, in the place of the large one the layouts are made for, is as
/// large on the screen and breaks its lines at the same words.
#[test]
fn a_smaller_font_stands_in_for_a_larger_one() {
    let font = |n: u32| {
        let glyph = GlyphRect {
            x: 0,
            y: 0,
            w: 6 * n,
            h: 8 * n,
            x_offset: n as i32,
            advance: 8 * n as i32,
        };
        let (image, size) = (HudImage::MessageFont, (64 * n, 64 * n));
        BitmapFont::new(image, size, vec![glyph], Vec::new(), 10 * n as i32).expect("a font")
    };
    let (large, small) = (font(4), font(1).standing_in_for(40));
    assert_eq!(small.line_height(), large.line_height());
    assert_eq!(small.width("abc"), large.width("abc"));
    let lines = |f: &BitmapFont| {
        let mut lines = Vec::new();
        f.wrap("one two three four", 9 * 32, |l| lines.push(l.to_owned()));
        lines
    };
    assert_eq!(lines(&small), lines(&large));
    assert_eq!(lines(&small), ["one two", "three", "four"]);
    let drawn = |f: &BitmapFont| {
        let mut out = HudFrame::default();
        let at = Vec2 { x: 100.0, y: 50.0 };
        f.draw_line(&mut out, "abc", at, 0.5, HAlign::Right, WHITE);
        out.cmds
    };
    assert_eq!(drawn(&small), drawn(&large));
    // A font without a height stays itself.
    assert_eq!(font(1).standing_in_for(0), font(1));
}
