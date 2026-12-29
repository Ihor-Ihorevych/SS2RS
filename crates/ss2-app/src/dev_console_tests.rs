use super::*;

fn key(key: KeyCode) -> InputEvent {
    InputEvent::Key {
        key,
        pressed: true,
        repeat: false,
    }
}

fn type_line(dev: &mut DevConsole, line: &str) {
    assert_eq!(
        dev.event(&InputEvent::Text(line.into()), false),
        Some(false)
    );
    assert_eq!(dev.event(&key(KeyCode::Enter), false), Some(false));
}

fn open(dev: &mut DevConsole) {
    assert_eq!(dev.event(&key(KeyCode::Backquote), false), Some(true));
    // The text the key makes after it is not typed.
    assert_eq!(dev.event(&InputEvent::Text("`".into()), false), Some(false));
}

#[test]
fn a_closed_console_leaves_every_event_to_the_game_and_draws_nothing() {
    let mut dev = DevConsole::new();
    for event in [
        key(KeyCode::W),
        key(KeyCode::Escape),
        InputEvent::Text("w".into()),
        InputEvent::MouseMotion { dx: 1.0, dy: 1.0 },
    ] {
        assert_eq!(dev.event(&event, false), None, "{event:?}");
    }
    assert!(!dev.is_open());
    assert!(dev.overlay().is_none());
}

#[test]
fn the_back_quote_opens_it_and_it_then_takes_the_keyboard_and_the_mouse() {
    let mut dev = DevConsole::new();
    open(&mut dev);
    assert!(dev.is_open());
    assert!(dev.overlay().is_some());
    for event in [
        key(KeyCode::W),
        InputEvent::Key {
            key: KeyCode::W,
            pressed: false,
            repeat: false,
        },
        InputEvent::MouseMotion { dx: 3.0, dy: 0.0 },
        InputEvent::CursorMoved { x: 1.0, y: 2.0 },
    ] {
        assert_eq!(dev.event(&event, false), Some(false), "{event:?}");
    }
    // Escape closes it.
    assert_eq!(dev.event(&key(KeyCode::Escape), false), Some(false));
    assert!(!dev.is_open());
    assert_eq!(dev.event(&key(KeyCode::Escape), false), None);
}

#[test]
fn a_text_field_keeps_the_back_quote_to_itself() {
    let mut dev = DevConsole::new();
    assert_eq!(dev.event(&key(KeyCode::Backquote), true), None);
    assert!(!dev.is_open());
}

#[test]
fn r_show_fps_draws_the_frame_rate_in_a_corner() {
    let mut dev = DevConsole::new();
    for _ in 0..30 {
        dev.record_frame(Duration::from_millis(10));
    }
    assert!(dev.overlay().is_none());
    open(&mut dev);
    type_line(&mut dev, "r_show_fps 1");
    // Closed again, the overlay stays.
    assert_eq!(dev.event(&key(KeyCode::Backquote), false), Some(false));
    assert!(!dev.is_open());
    let list = dev.overlay().expect("the fps overlay");
    let text: Vec<&str> = list.texts.iter().map(|t| &*t.text).collect();
    assert_eq!(text[0], "100 fps", "{text:?}");
    assert!(!list.quads.is_empty());
    // And off again.
    open(&mut dev);
    type_line(&mut dev, "toggle r_show_fps");
    assert_eq!(dev.event(&key(KeyCode::Escape), false), Some(false));
    assert!(dev.overlay().is_none());
}

#[test]
fn r_gpu_times_draws_the_lines_the_app_gives_it_in_the_top_left_corner() {
    let mut dev = DevConsole::new();
    assert!(!dev.gpu_times_on());
    dev.set_gpu_lines(vec![
        "gpu 1.50 ms".to_owned(),
        "  world        1.20".to_owned(),
    ]);
    // Lines alone draw nothing while the variable is off.
    assert!(dev.overlay().is_none());
    open(&mut dev);
    type_line(&mut dev, "r_gpu_times 1");
    assert_eq!(dev.event(&key(KeyCode::Escape), false), Some(false));
    assert!(dev.gpu_times_on());
    let list = dev.overlay().expect("the gpu overlay");
    let text: Vec<&str> = list.texts.iter().map(|t| &*t.text).collect();
    assert_eq!(text, ["gpu 1.50 ms", "  world        1.20"]);
    assert!(list.texts[0].pos.x < 100.0, "the left side of the screen");
}

#[test]
fn net_graph_says_there_is_no_session() {
    let mut dev = DevConsole::new();
    open(&mut dev);
    type_line(&mut dev, "net_graph 1");
    assert_eq!(dev.event(&key(KeyCode::Escape), false), Some(false));
    let list = dev.overlay().expect("the net overlay");
    assert!(list.texts.iter().any(|t| t.text.contains("no network")));
}

#[test]
fn map_and_quit_ask_the_app() {
    let mut dev = DevConsole::new();
    open(&mut dev);
    type_line(&mut dev, "map 1_1_jungle");
    type_line(&mut dev, "quit");
    type_line(&mut dev, "map");
    assert_eq!(
        dev.take_requests(),
        vec![
            ConsoleRequest::Map("1_1_jungle".into()),
            ConsoleRequest::Quit
        ]
    );
    assert!(dev.take_requests().is_empty());
}

#[test]
fn the_overlay_goes_over_a_frame() {
    let mut dev = DevConsole::new();
    open(&mut dev);
    let overlay = dev.overlay().unwrap();
    let mut base = UiFrame::new();
    base.quad(
        ss2_ui::Rect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        },
        ss2_ui::Color([1.0; 4]),
    );
    let both = over(&base, &overlay);
    assert_eq!(
        both.commands().len(),
        1 + overlay.quads.len() + overlay.texts.len() + overlay.titles.len()
    );
    // The picture underneath is first.
    assert_eq!(both.commands()[0], base.commands()[0]);
}

/// T10-134: what is rendered and what F12 captures are one decision, with the console over it.
#[test]
fn the_console_is_part_of_every_picture() {
    let mut dev = DevConsole::new();
    open(&mut dev);
    let overlay = dev.overlay().unwrap();
    let count = overlay.quads.len() + overlay.texts.len() + overlay.titles.len();
    let empty = UiFrame::new();
    match picture(true, &empty, None, &DrawList::default(), Some(&overlay)) {
        Picture::WorldFrame(frame) => assert_eq!(frame.commands().len(), count),
        _ => panic!("a world with an empty HUD still shows the console"),
    }
    match picture(
        false,
        &empty,
        Some(&empty),
        &DrawList::default(),
        Some(&overlay),
    ) {
        Picture::Frame(frame) => assert_eq!(frame.commands().len(), count),
        _ => panic!("a screen shows the console"),
    }
    assert!(matches!(
        picture(true, &empty, None, &DrawList::default(), None),
        Picture::World
    ));
    // The plain list, with nothing over it, is drawn as it is; with an overlay it is made a frame with the overlay after it.
    assert!(matches!(
        picture(false, &empty, None, &DrawList::default(), None),
        Picture::Plain
    ));
    match picture(false, &empty, None, &DrawList::default(), Some(&overlay)) {
        Picture::Frame(frame) => assert_eq!(frame.commands().len(), count),
        _ => panic!("a plain screen shows the console too"),
    }
}

/// T03-146: nothing of the screen behind is drawn over the keyboard: of a plain list's quads and text the keyboard's come last,
/// so its keys cover the screen's words and its own labels are over its keys.
#[test]
fn a_plain_screens_words_are_not_drawn_over_the_keyboard() {
    use ss2_render::UiCommand;
    use ss2_ui::touch_keyboard::TouchKeyboard;
    let screen = ss2_ui::Rect {
        x: 0.0,
        y: 0.0,
        w: 2400.0,
        h: 1080.0,
    };
    let mut keyboard = DrawList::default();
    TouchKeyboard::default().draw(screen, &mut keyboard);
    let area = TouchKeyboard::area(screen);
    // A screen whose words run across the keyboard's place.
    let mut under = DrawList::default();
    under.quads.push(ss2_ui::draw::Quad {
        rect: screen,
        color: ss2_ui::Color([0.1; 4]),
    });
    under.texts.push(ss2_ui::draw::TextRun {
        pos: ss2_ui::Vec2 {
            x: 1200.0,
            y: area.y + area.h / 2.0,
        },
        text: "Choose Game Folder...".into(),
        size: 40.0,
        color: ss2_ui::Color([1.0; 4]),
        align: ss2_ui::TextAlign::Center,
        wrap: None,
        spans: Vec::new(),
    });
    let frame = match picture(false, &UiFrame::new(), None, &under, Some(&keyboard)) {
        Picture::Frame(frame) => frame.into_owned(),
        _ => panic!("a frame"),
    };
    let commands = frame.commands();
    let words = commands
        .iter()
        .position(|c| matches!(c, UiCommand::Text(t) if &*t.text == "Choose Game Folder..."))
        .expect("the screen's words");
    // Every quad of the keyboard (its panel and keys) comes after the screen's words.
    let first_key = commands
        .iter()
        .rposition(|c| matches!(c, UiCommand::Quad(q) if q.rect.y >= area.y))
        .expect("keys");
    let panel = commands
        .iter()
        .position(|c| matches!(c, UiCommand::Quad(q) if q.rect.y >= area.y - 1.0 && q.rect.w >= area.w - 1.0))
        .expect("the panel");
    assert!(words < panel && panel < first_key);
    // No word of the screen after the panel.
    assert!(
        commands[panel..].iter().all(|c| match c {
            UiCommand::Text(t) => &*t.text != "Choose Game Folder...",
            _ => true,
        }),
        "the screen's words come after the keyboard's panel"
    );
}

#[test]
fn r_debug_switches_the_overlays_and_the_gameplay_one_starts_on() {
    use ss2_render_api::{DebugCategory, DebugDraw};
    let mut dev = DevConsole::new();
    let mut debug = DebugDraw::new(16, 0);
    dev.apply_debug(&mut debug);
    assert!(debug.overlays().is_enabled(DebugCategory::Gameplay));
    open(&mut dev);
    type_line(&mut dev, "r_debug gameplay");
    dev.apply_debug(&mut debug);
    assert!(!debug.overlays().is_enabled(DebugCategory::Gameplay));
}

#[test]
fn r_draw_world_leaves_the_geometry_out_only_with_cheats_on() {
    let mut dev = DevConsole::new();
    assert!(dev.world_drawn());
    dev.run("r_draw_world 0");
    assert!(dev.world_drawn(), "sv_cheats is off");
    dev.run("sv_cheats 1");
    assert!(!dev.world_drawn());
    dev.run("sv_cheats 0");
    assert!(dev.world_drawn());
}

#[test]
fn r_debug_net_is_switched_on_in_a_game_whose_cheats_are_locked() {
    use ss2_render_api::{DebugCategory, DebugDraw};
    let mut dev = DevConsole::new();
    dev.cheats().set_locked(true);
    dev.run("r_debug net");
    let mut debug = DebugDraw::new(16, 0);
    dev.apply_debug(&mut debug);
    assert!(debug.overlays().is_enabled(DebugCategory::Net));
}

/// What the console shows of the line being typed.
fn typed(dev: &DevConsole) -> String {
    dev.overlay()
        .map(|list| {
            list.texts
                .iter()
                .map(|t| t.text.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// T10-169: the key that opens the console is a dead key on some layouts (German `^`): it makes no text, and the text left out after it must not be
/// the first letter the player types.
#[test]
fn a_back_quote_key_that_makes_no_text_does_not_cost_the_first_letter() {
    let mut dev = DevConsole::new();
    assert_eq!(dev.event(&key(KeyCode::Backquote), false), Some(true));
    // No text comes; the key goes up; the player types.
    dev.event(
        &InputEvent::Key {
            key: KeyCode::Backquote,
            pressed: false,
            repeat: false,
        },
        false,
    );
    assert_eq!(
        dev.event(&InputEvent::Text("zq".into()), false),
        Some(false)
    );
    assert!(typed(&dev).contains("zq"), "{}", typed(&dev));
    // The usual layout: the text of the key comes at once and is left out.
    let mut usual = DevConsole::new();
    open(&mut usual);
    usual.event(&InputEvent::Text("zq".into()), false);
    assert!(typed(&usual).contains("zq"));
}
