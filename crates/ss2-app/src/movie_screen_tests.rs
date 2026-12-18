use std::time::Duration;

use ss2_platform_api::{GamepadAxis, GamepadButton, InputEvent, KeyCode, MouseButton};
use ss2_vfs::MemoryVfs;

use super::*;

/// A 70 by 46 movie of a few frames with sound (made for the decoder's tests; nothing of the game's).
const FIXTURE: &[u8] = include_bytes!("../../../testdata/video/synthetic_70x46.ogg");
const SUBTITLES: &str = "1\r\n00:00:00,100 --> 00:00:00,600\r\nHello there\r\n";

fn env(vfs: Option<Arc<dyn Vfs>>) -> MovieEnv<'static> {
    MovieEnv {
        vfs,
        audio: None,
        renderer: None,
        window: (1280, 720),
        focused: true,
    }
}

fn install() -> Arc<dyn Vfs> {
    let files: [(&str, &[u8]); 2] = [
        ("Content/SeriousSam2/Movies/Ntsc/test.ogv", FIXTURE),
        ("Content/SeriousSam2/Movies/test.srt", SUBTITLES.as_bytes()),
    ];
    Arc::new(MemoryVfs::from_files(files).expect("files"))
}

/// Step the screen in 50 ms steps (the movie opens on a thread, so a real moment passes between steps) until it is done or
/// `limit` steps were taken. Returns the steps taken and whether it finished.
fn run(screen: &mut MovieScreen, env: &mut MovieEnv<'_>, limit: usize) -> (usize, bool) {
    for step in 1..=limit {
        if screen.update(0.05, env) {
            return (step, true);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    (limit, false)
}

fn key(key: KeyCode) -> InputEvent {
    InputEvent::Key {
        key,
        pressed: true,
        repeat: false,
    }
}

#[test]
fn the_movie_keys_skip_it_and_the_others_do_not() {
    for k in [KeyCode::Escape, KeyCode::Enter, KeyCode::Space] {
        assert!(is_skip_input(&key(k)), "{k:?}");
    }
    assert!(!is_skip_input(&key(KeyCode::A)));
    assert!(!is_skip_input(&InputEvent::Key {
        key: KeyCode::Escape,
        pressed: false,
        repeat: false
    }));
    assert!(!is_skip_input(&InputEvent::Key {
        key: KeyCode::Escape,
        pressed: true,
        repeat: true
    }));
    assert!(is_skip_input(&InputEvent::MouseButton {
        button: MouseButton::Left,
        pressed: true
    }));
    assert!(!is_skip_input(&InputEvent::MouseButton {
        button: MouseButton::Left,
        pressed: false
    }));
    assert!(!is_skip_input(&InputEvent::MouseMotion {
        dx: 3.0,
        dy: 1.0
    }));
    for b in [
        GamepadButton::South,
        GamepadButton::East,
        GamepadButton::Start,
        GamepadButton::Select,
    ] {
        assert!(
            is_skip_input(&InputEvent::GamepadButton {
                pad: ss2_platform_api::GamepadId(0),
                button: b,
                pressed: true
            }),
            "{b:?}"
        );
    }
    assert!(is_skip_input(&InputEvent::GamepadAxis {
        pad: ss2_platform_api::GamepadId(0),
        axis: GamepadAxis::RightTrigger,
        value: 0.9
    }));
    assert!(!is_skip_input(&InputEvent::GamepadAxis {
        pad: ss2_platform_api::GamepadId(0),
        axis: GamepadAxis::RightTrigger,
        value: 0.2
    }));
}

#[test]
fn the_picture_is_fitted_in_the_window_and_centred() {
    let area = Rect {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
    };
    // A 16:9 picture fills a 16:9 window.
    let full = letterbox(area, 16.0 / 9.0);
    assert!((full.w - 1920.0).abs() < 0.01 && (full.h - 1080.0).abs() < 0.01);
    // A 4:3 picture in a 16:9 window has bars at the sides.
    let narrow = letterbox(area, 4.0 / 3.0);
    assert!((narrow.h - 1080.0).abs() < 0.01 && (narrow.w - 1440.0).abs() < 0.01);
    assert!((narrow.x - 240.0).abs() < 0.01 && narrow.y.abs() < 0.01);
    // A wide picture has bars above and below.
    let wide = letterbox(area, 2.0);
    assert!((wide.w - 1920.0).abs() < 0.01 && (wide.h - 960.0).abs() < 0.01);
    assert!((wide.y - 60.0).abs() < 0.01);
    // A shifted area keeps its offset; nonsense aspects leave the area as it is.
    let shifted = Rect {
        x: -100.0,
        y: 0.0,
        w: 2120.0,
        h: 1080.0,
    };
    assert!((letterbox(shifted, 16.0 / 9.0).x - (-100.0 + (2120.0 - 1920.0) / 2.0)).abs() < 0.01);
    assert_eq!(letterbox(area, 0.0), area);
    assert_eq!(letterbox(area, f32::NAN), area);
}

#[test]
fn the_picture_fades_in_and_a_skip_fades_it_out() {
    assert_eq!(fade_level(0.0, None), 0.0);
    assert!((fade_level(FADE_IN / 2.0, None) - 0.5).abs() < 1e-6);
    assert_eq!(fade_level(3.0, None), 1.0);
    assert!((fade_level(3.0, Some(FADE_OUT / 2.0)) - 0.5).abs() < 1e-6);
    assert_eq!(fade_level(3.0, Some(FADE_OUT)), 0.0);
    assert_eq!(fade_level(3.0, Some(10.0)), 0.0);
}

#[test]
fn nothing_to_play_is_done_at_once() {
    let mut empty = MovieScreen::new(Vec::new());
    assert!(empty.update(0.016, &mut env(None)));
    // Movies with no game data are skipped.
    let mut none = MovieScreen::new(vec!["Content/SeriousSam2/Movies/Ntsc/test.ogv".into()]);
    assert!(none.update(0.016, &mut env(None)));
}

#[test]
fn a_missing_or_broken_movie_is_skipped_without_trouble() {
    let mut screen = MovieScreen::new(vec![
        "Content/SeriousSam2/Movies/Ntsc/nothere.ogv".into(),
        "Content/SeriousSam2/Movies/Ntsc/old.xmv".into(),
        "Content/SeriousSam2/Movies/Ntsc/garbage.ogv".into(),
    ]);
    let files: [(&str, &[u8]); 1] = [(
        "Content/SeriousSam2/Movies/Ntsc/garbage.ogv",
        b"this is not an ogg file",
    )];
    let vfs: Arc<dyn Vfs> = Arc::new(MemoryVfs::from_files(files).expect("files"));
    let (_, done) = run(&mut screen, &mut env(Some(vfs)), 400);
    assert!(done, "the list ended");
}

#[test]
fn a_movie_plays_to_its_end_and_the_next_one_follows() {
    let mut screen = MovieScreen::new(vec![
        "Content/SeriousSam2/Movies/Ntsc/test.ogv".into(),
        "Content/SeriousSam2/Movies/Ntsc/test.ogv".into(),
    ]);
    let mut env = env(Some(install()));
    let (steps, done) = run(&mut screen, &mut env, 2000);
    assert!(done);
    // Two plays of the same movie take twice its length (50 ms steps), not a single step.
    let seconds = Movie::open(FIXTURE.to_vec())
        .expect("movie")
        .info()
        .duration();
    assert!(
        steps as f64 * 0.05 >= 2.0 * seconds - 0.2,
        "{steps} steps for two plays of {seconds} s"
    );
    assert!(steps as f64 * 0.05 < 2.0 * seconds + 4.0, "{steps} steps");
}

#[test]
fn a_movie_can_be_skipped_only_after_its_first_second() {
    // A movie much longer than a second is made by listing it often; here the fixture's own length may be short, so look at
    // the gate itself on a movie that is being shown.
    let mut screen = MovieScreen::new(vec!["Content/SeriousSam2/Movies/Ntsc/test.ogv".into()]);
    let mut env = env(Some(install()));
    // Wait for it to open (a step with no time passing).
    for _ in 0..500 {
        screen.update(0.0, &mut env);
        if matches!(screen.current, Some(Current::Showing(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(matches!(screen.current, Some(Current::Showing(_))));
    assert!(!screen.request_skip(), "no skip at the start");
    if let Some(Current::Showing(show)) = &mut screen.current {
        show.real = SKIP_AFTER + 0.01;
    }
    assert!(screen.request_skip(), "a skip after a second");
    assert!(!screen.request_skip(), "a skip is asked once");
    // The skip ends the movie in about half a second.
    let (steps, done) = run(&mut screen, &mut env, 100);
    assert!(done);
    assert!(steps as f64 * 0.05 <= FADE_OUT + 0.11, "{steps} steps");
}

#[test]
fn a_window_without_focus_holds_the_movie() {
    let mut screen = MovieScreen::new(vec!["Content/SeriousSam2/Movies/Ntsc/test.ogv".into()]);
    let mut env = env(Some(install()));
    for _ in 0..500 {
        screen.update(0.0, &mut env);
        if matches!(screen.current, Some(Current::Showing(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    env.focused = false;
    for _ in 0..200 {
        assert!(
            !screen.update(0.05, &mut env),
            "a movie without focus does not run on"
        );
    }
    env.focused = true;
    let (_, done) = run(&mut screen, &mut env, 2000);
    assert!(done);
}

#[test]
fn the_subtitle_of_the_clock_is_drawn() {
    let mut screen = MovieScreen::new(vec!["Content/SeriousSam2/Movies/Ntsc/test.ogv".into()]);
    let mut env = env(Some(install()));
    let mut text_seen = false;
    for _ in 0..2000 {
        let done = screen.update(0.05, &mut env);
        text_seen |= format!("{:?}", screen.frame()).contains("Hello there");
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(text_seen, "the cue's text reached the frame");
}
