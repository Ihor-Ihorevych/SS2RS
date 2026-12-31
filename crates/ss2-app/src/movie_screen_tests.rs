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
        volume: 1.0,
        style: ss2_ui::accessibility::AccessibilitySettings::default().subtitle_style([1.0; 3]),
        speech: SpeechSettings::default(),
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
fn there_is_no_fade_in_and_a_skip_fades_everything_out_in_a_straight_line() {
    assert_eq!(fade_level(None), 1.0);
    assert_eq!(fade_level(Some(0.0)), 1.0);
    assert!((fade_level(Some(FADE_OUT / 2.0)) - 0.5).abs() < 1e-6);
    assert!((fade_level(Some(FADE_OUT / 4.0)) - 0.75).abs() < 1e-6);
    assert_eq!(fade_level(Some(FADE_OUT)), 0.0);
    assert_eq!(fade_level(Some(10.0)), 0.0);
    assert_eq!(FADE_OUT, 0.5);
}

#[test]
fn a_credit_fades_in_over_its_first_second_and_out_over_its_last() {
    assert_eq!(credit_alpha(0.5, 1.0, 6.0), 0.0, "before");
    assert_eq!(credit_alpha(6.5, 1.0, 6.0), 0.0, "after");
    assert!((credit_alpha(1.25, 1.0, 6.0) - 0.25).abs() < 1e-6);
    assert_eq!(credit_alpha(3.0, 1.0, 6.0), 1.0);
    assert!((credit_alpha(5.5, 1.0, 6.0) - 0.5).abs() < 1e-6);
    // A cue shorter than two seconds never reaches full strength.
    assert!(credit_alpha(1.5, 1.0, 2.0) <= 0.5 + 1e-6);
}

#[test]
fn the_lettering_screen_is_four_by_three_in_any_window() {
    for window in [(1280, 720), (1024, 768), (800, 1000)] {
        let area = text_area(window).expect("area");
        assert!((area.w / area.h - 4.0 / 3.0).abs() < 1e-3, "{window:?}");
    }
}

#[test]
fn a_credit_is_drawn_centred_on_its_place_and_a_subtitle_on_a_bar() {
    let crt = "1\r\n00:00:00,000 --> 00:00:10,000\r\n<B pos=\"100,200\">Title\r\nName\r\n";
    let files: [(&str, &[u8]); 3] = [
        ("Content/SeriousSam2/Movies/Ntsc/test.ogv", FIXTURE),
        ("Content/SeriousSam2/Movies/test.srt", SUBTITLES.as_bytes()),
        ("Content/SeriousSam2/Movies/test.crt", crt.as_bytes()),
    ];
    let vfs: Arc<dyn Vfs> = Arc::new(MemoryVfs::from_files(files).expect("files"));
    let mut screen = MovieScreen::new(vec!["Content/SeriousSam2/Movies/Ntsc/test.ogv".into()]);
    let mut env = env(Some(vfs));
    let mut seen = None;
    for _ in 0..2000 {
        let done = screen.update(0.05, &mut env);
        let text = format!("{:?}", screen.frame());
        if text.contains("Hello there") && text.contains("Name") {
            seen = Some(text);
            break;
        }
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let text = seen.expect("a subtitle and a credit at the same time");
    assert!(text.contains("Quad"), "the bar behind the subtitle: {text}");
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

/// The test movie on the screen, without sound.
pub(crate) fn silent_movie() -> MovieScreen {
    showing(&mut env(Some(install())))
}

/// A screen that shows the test movie.
fn showing(env: &mut MovieEnv<'_>) -> MovieScreen {
    let mut screen = MovieScreen::new(vec!["Content/SeriousSam2/Movies/Ntsc/test.ogv".into()]);
    for _ in 0..500 {
        screen.update(0.0, env);
        if matches!(screen.current, Some(Current::Showing(_))) {
            return screen;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the movie does not open");
}

/// T03-155: a phone draws no frame once the app has left the screen. The movie's sound stops all the same, and the time away is
/// not part of the movie.
#[test]
fn a_movie_stops_with_the_focus_and_not_with_the_next_frame() {
    let mut audio = crate::audio_out::start_headless(None).expect("the headless device");
    let mut env = env(Some(install()));
    env.audio = Some(&mut audio);
    let mut screen = showing(&mut env);
    let frames = |screen: &MovieScreen| match &screen.current {
        Some(Current::Showing(show)) => {
            show.sound
                .as_ref()
                .expect("its sound")
                .handle
                .status()
                .consumed_frames
        }
        _ => panic!("the movie is over"),
    };
    env.focused = false;
    screen.follow_focus(&env);
    std::thread::sleep(Duration::from_millis(100));
    let at = frames(&screen);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(frames(&screen), at, "the sound went on");
    env.focused = true;
    screen.follow_focus(&env);
    for _ in 0..500 {
        if frames(&screen) > at {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(frames(&screen) > at, "the sound goes on where it was");
}

/// T03-155: without sound the movie's clock is the frames', and the first one after a call brings all of its time.
#[test]
fn the_time_away_is_not_part_of_a_movie() {
    let mut env = env(Some(install()));
    let mut screen = showing(&mut env);
    env.focused = false;
    screen.follow_focus(&env);
    env.focused = true;
    screen.follow_focus(&env);
    assert!(!screen.update(600.0, &mut env), "the movie was skipped");
    assert!(run(&mut screen, &mut env, 2000).1);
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

/// The real movies are 640 by 368 (1.739): in a 16:9 window the picture has thin bars at the sides, in a 4:3 window
/// broad ones above and below, and in both it is centred, keeps its shape and stays inside the window.
#[test]
fn a_real_movie_shape_is_letterboxed_in_16_9_and_4_3_windows() {
    let aspect = 640.0 / 368.0;
    for window in [
        (1920, 1080),
        (1280, 720),
        (1024, 768),
        (1600, 1200),
        (800, 600),
    ] {
        let canvas = crate::window_canvas(window.0, window.1).expect("a canvas");
        let rect = picture_rect(window, aspect).expect("a rectangle");
        // The rectangle is in the canvas units of the screens: its window pixels are the corners through the canvas.
        let top_left = canvas.to_screen(Vec2 {
            x: rect.x,
            y: rect.y,
        });
        let bottom_right = canvas.to_screen(Vec2 {
            x: rect.x + rect.w,
            y: rect.y + rect.h,
        });
        let (w, h) = (bottom_right.x - top_left.x, bottom_right.y - top_left.y);
        let (ww, wh) = (window.0 as f32, window.1 as f32);
        assert!(
            (w / h - aspect).abs() < 0.002,
            "{window:?}: the shape is kept ({w}x{h})"
        );
        assert!(
            top_left.x >= -0.5
                && top_left.y >= -0.5
                && bottom_right.x <= ww + 0.5
                && bottom_right.y <= wh + 0.5,
            "{window:?}: inside the window"
        );
        assert!(
            ((top_left.x + bottom_right.x) / 2.0 - ww / 2.0).abs() < 0.5
                && ((top_left.y + bottom_right.y) / 2.0 - wh / 2.0).abs() < 0.5,
            "{window:?}: centred"
        );
        // It is as large as it can be: it touches the window's sides or its top and bottom.
        assert!((w - ww).abs() < 0.5 || (h - wh).abs() < 0.5, "{window:?}");
    }
    // 16:9 (1.778) is wider than the picture: full height, bars at the sides of 1.2 %; 4:3 is narrower: full width.
    let wide = picture_rect((1920, 1080), aspect).unwrap();
    assert!((wide.h - 1080.0).abs() < 0.01 && wide.w < 1920.0 && wide.w > 1850.0);
    let boxy = crate::window_canvas(1024, 768).unwrap();
    let rect = picture_rect((1024, 768), aspect).unwrap();
    let width_px = rect.w * boxy.scale;
    assert!(
        (width_px - 1024.0).abs() < 0.5,
        "full width in 4:3: {width_px}"
    );
    assert!(
        rect.h * boxy.scale < 768.0 * 0.8,
        "broad bars above and below"
    );
    assert!(picture_rect((0, 0), aspect).is_none());
}

#[test]
fn the_movie_volume_is_the_movie_sliders_alone_whatever_the_interface_slider_says() {
    // The interface bus multiplies it again, so the product is the movie volume.
    for (movie, interface) in [(0.9_f32, 1.0_f32), (0.8, 0.8), (0.4, 0.5), (0.0, 1.0)] {
        let gain = movie_gain(movie, interface);
        assert!(
            (gain * interface - movie).abs() < 1e-6,
            "{movie} {interface}"
        );
    }
    // It cannot be louder than the bus's full volume, and a silent interface bus silences it.
    assert_eq!(movie_gain(0.9, 0.3), 1.0);
    assert_eq!(movie_gain(0.9, 0.0), 0.0);
    assert_eq!(movie_gain(f32::NAN, 1.0), 0.0);
    assert_eq!(movie_gain(2.0, 1.0), 1.0);
    assert_eq!(movie_gain(-1.0, 1.0), 0.0);
}

#[test]
fn the_clock_follows_the_audio_position() {
    let dt = 1.0 / 60.0;
    // Together: eased a tenth of the way, never a step.
    let c = follow_audio(1.0, dt, 1.0 + dt + 0.05);
    assert!((c - (1.0 + dt + 0.005)).abs() < 1e-9);
    // The sound ahead by more than the jump: the clock is put on it; behind by more: put back on it too.
    assert_eq!(follow_audio(1.0, dt, 2.0), 2.0);
    assert_eq!(follow_audio(5.0, dt, 4.0), 4.0);
    // The sound exactly at the clock's new time leaves the clock where it is.
    assert!((follow_audio(1.0, dt, 1.0 + dt) - (1.0 + dt)).abs() < 1e-12);
}

/// T06-091: the picture follows what is heard, not what the mixer has played.
#[test]
fn the_heard_position_is_behind_the_mixed_one_by_the_mix_ahead_and_the_output_delay() {
    // 40 ms mixed ahead and 12 ms of the output's own.
    let lead = output_lead(40.0, Some(12.0));
    assert!((lead - 0.052).abs() < 1e-9);
    assert!((output_lead(40.0, None) - 0.040).abs() < 1e-9);
    assert_eq!(output_lead(f32::NAN, Some(-5.0)), 0.0);
    // One second mixed at 44.1 kHz: 0.948 s heard.
    let heard = heard_seconds(44_100, 44_100, lead, 0.0).unwrap();
    assert!((heard - 0.948).abs() < 1e-9, "{heard}");
    // Nothing is heard until the mixed audio is past the lead; never below zero.
    assert_eq!(heard_seconds(2_000, 44_100, lead, 0.0), None);
    assert_eq!(heard_seconds(0, 44_100, lead, 0.0), None);
    assert_eq!(heard_seconds(44_100, 0, lead, 0.0), None);
    // A longer lead (the mix-ahead grew) does not take the position back.
    let longer = heard_seconds(44_100, 44_100, 0.2, heard).unwrap();
    assert_eq!(longer, heard);
    // Without a lead it is what the mixer played.
    assert_eq!(heard_seconds(22_050, 44_100, 0.0, 0.0), Some(0.5));
}

#[test]
fn the_opening_movies_are_the_ones_the_install_has_in_the_original_order() {
    let none: Arc<dyn Vfs> = Arc::new(MemoryVfs::from_files(Vec::<(&str, &[u8])>::new()).unwrap());
    assert!(boot_movies(none.as_ref()).is_empty());
    let boot: [(&str, &[u8]); 1] = [("Content/SeriousSam2/Movies/Ntsc/Boot.ogv", FIXTURE)];
    let only: Arc<dyn Vfs> = Arc::new(MemoryVfs::from_files(boot).unwrap());
    assert_eq!(
        boot_movies(only.as_ref()),
        ["Content/SeriousSam2/Movies/NTSC/Boot.ogv"]
    );
    let both: [(&str, &[u8]); 2] = [
        ("Content/SeriousSam2/Movies/Ntsc/Boot.ogv", FIXTURE),
        ("Content/SeriousSam2/Movies/Ntsc/Boot_3rdParty.ogv", FIXTURE),
    ];
    let both: Arc<dyn Vfs> = Arc::new(MemoryVfs::from_files(both).unwrap());
    let movies = boot_movies(both.as_ref());
    assert_eq!(movies.len(), 2);
    assert!(movies[0].ends_with("Boot_3rdParty.ogv") && movies[1].ends_with("Boot.ogv"));
}

/// T08-172: who skips a movie, or leaves it, does not hear its narrator over what comes next. One who saw it to its end does.
#[test]
fn the_line_being_spoken_ends_with_a_movie_that_is_skipped() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum End {
        Skipped,
        Left,
        Seen,
    }
    for how in [End::Skipped, End::Left, End::Seen] {
        let mut audio = crate::audio_out::start_headless(None).expect("the headless device");
        let line = ss2_audio_api::SoundId::from_raw(9_999).expect("an id");
        let ten_seconds = ss2_audio::SampleBuffer::new(48_000, 1, vec![0.1; 480_000]);
        audio
            .engine()
            .add_sound(line, ten_seconds.expect("a buffer"));
        let voice = audio.play(line, &PlayParams::ui()).expect("a voice");
        let mut env = env(Some(install()));
        env.audio = Some(&mut audio);
        let mut screen = showing(&mut env);
        if let Some(Current::Showing(show)) = &mut screen.current {
            show.spoken.push(voice);
        }
        match how {
            End::Skipped => screen.end(&mut env),
            End::Left => screen.release(&mut env),
            End::Seen => {}
        }
        assert!(run(&mut screen, &mut env, 2000).1, "{how:?}");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(
            audio.engine().is_playing(voice),
            how == End::Seen,
            "{how:?}"
        );
    }
}
