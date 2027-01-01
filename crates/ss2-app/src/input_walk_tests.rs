//! T10-166: every screen reached, used and left with one device alone. A player with a pad, one with a keyboard and one
//! with a mouse walk the same way through the app, each with nothing but the events his device sends.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ss2_core::math::Vec3;
use ss2_platform_api::GamepadId;
use ss2_ui::ScreenId;
use ss2_ui::profile_screen::ProfileScreen;
use ss2_ui::slot_screen::SlotMode;

use super::tests::{app, app_choosing, force_game_over};
use super::*;
use crate::controls::InHand;
use crate::play::TEST_ROOM_ID;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Device {
    Pad,
    Keys,
    Mouse,
}

/// Something of the screen that can be chosen.
#[derive(Debug)]
struct Spot {
    rect: ss2_ui::Rect,
    label: String,
    focused: bool,
}

/// A player with one device.
struct Player {
    a: App,
    device: Device,
    frames: u64,
}

impl Player {
    fn new(mut a: App, device: Device) -> Self {
        a.menu.set_original(true);
        a.test_canvas = ss2_ui::Canvas::fit(ss2_ui::CANVAS_W as u32, ss2_ui::CANVAS_H as u32);
        Self {
            a,
            device,
            frames: 0,
        }
    }

    fn send(&mut self, input: InputEvent) {
        self.a.event(PlatformEvent::Input(input));
    }

    fn frame(&mut self) {
        self.frames += 1;
        self.a.frame(&FrameInfo {
            index: self.frames,
            delta: Duration::from_secs_f64(1.0 / 60.0),
        });
    }

    fn wait(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !done(&self.a) {
            assert!(
                Instant::now() < until,
                "{:?}: {what} never came",
                self.device
            );
            self.frame();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_for_play(&mut self) {
        self.wait("play", |a| a.is_playing() && !a.entering());
    }

    fn button(&mut self, button: GamepadButton) {
        assert_eq!(self.device, Device::Pad);
        for pressed in [true, false] {
            self.send(InputEvent::GamepadButton {
                pad: GamepadId(0),
                button,
                pressed,
            });
        }
        self.frame();
    }

    fn key(&mut self, key: KeyCode) {
        assert_eq!(self.device, Device::Keys);
        for pressed in [true, false] {
            self.send(InputEvent::Key {
                key,
                pressed,
                repeat: false,
            });
        }
        self.frame();
    }

    fn mouse(&mut self, button: MouseButton) {
        assert_eq!(self.device, Device::Mouse);
        for pressed in [true, false] {
            self.send(InputEvent::MouseButton { button, pressed });
        }
        self.frame();
    }

    fn point_at(&mut self, rect: ss2_ui::Rect) {
        self.send(InputEvent::CursorMoved {
            x: rect.x + rect.w / 2.0,
            y: rect.y + rect.h / 2.0,
        });
    }

    fn click(&mut self, rect: ss2_ui::Rect) {
        self.point_at(rect);
        self.mouse(MouseButton::Left);
    }

    /// What can be chosen on the screen on top.
    fn spots(&self) -> Vec<Spot> {
        let a = &self.a;
        let spot = |rect, label: &str, focused| Spot {
            rect,
            label: label.to_owned(),
            focused,
        };
        let yes_no =
            |yes, no, on_yes: bool| vec![spot(yes, "yes", on_yes), spot(no, "no", !on_yes)];
        // The labels of the screens that only draw them.
        let written = |list: &ss2_ui::DrawList, r: ss2_ui::Rect| {
            let inside = |p: Vec2| p.y >= r.y && p.y < r.y + r.h && p.x >= r.x && p.x <= r.x + r.w;
            (list.texts.iter())
                .filter(|t| inside(t.pos))
                .map(|t| t.text.to_string())
                .collect::<String>()
        };
        if let Some(wizard) = &a.wizard {
            let mut list = ss2_ui::DrawList::default();
            wizard.draw_into(&mut list);
            let wizard = wizard.wizard();
            return (wizard.row_rects().into_iter())
                .map(|(i, r)| spot(r, &written(&list, r), i == wizard.focus()))
                .collect();
        }
        if let Some(screen) = &a.coop_screen {
            let view = screen.view();
            if let Some(notice) = view.notice {
                return vec![spot(notice.ok, "ok", true)];
            }
            if let Some(name) = view.naming {
                return vec![spot(name.ok, "ok", true)];
            }
            return (view.links.iter())
                .map(|l| spot(l.rect, &l.label, l.focused))
                .chain((view.rows.iter()).map(|r| spot(r.rect, r.label, r.focused)))
                .chain((view.list.iter()).map(|r| spot(r.rect, &r.label, r.focused)))
                .collect();
        }
        if let Some(screen) = &a.profile_screen {
            let view = screen.view();
            if let Some(notice) = view.notice {
                return vec![spot(notice.ok, "ok", true)];
            }
            if let Some(q) = view.question {
                return yes_no(q.yes, q.no, q.yes_focused);
            }
            if let Some(name) = view.naming {
                return vec![spot(name.ok, "ok", true)];
            }
            if let Some(hub) = view.hub {
                return (hub.iter())
                    .map(|r| spot(r.rect, r.label, r.focused))
                    .collect();
            }
            return (view.rows.iter())
                .map(|r| spot(r.rect, &r.label, r.focused))
                .collect();
        }
        if let Some(slots) = &a.slots {
            let view = slots.view();
            if let Some(q) = view.confirm {
                return yes_no(q.yes, q.no, q.yes_focused);
            }
            if let Some(name) = view.naming {
                return vec![spot(name.ok, "ok", true)];
            }
            return (view.rows.iter())
                .map(|r| spot(r.rect, &r.label, r.focused))
                .collect();
        }
        // The rows of the plain lists are the boxes they draw.
        let boxes = |list: &ss2_ui::DrawList| {
            (list.quads.iter())
                .map(|q| {
                    let label = (list.texts.iter())
                        .find(|t| q.rect.h < 200.0 && q.rect.contains(t.pos))
                        .map_or("", |t| t.text.as_ref());
                    spot(q.rect, label, q.color == ss2_ui::theme::FOCUSED)
                })
                .filter(|s| !s.label.is_empty())
                .collect()
        };
        if let Some(setup) = &a.setup {
            let mut list = ss2_ui::DrawList::default();
            setup.screen.draw(&mut list);
            return boxes(&list);
        }
        if let Some(Phase::Picking(picker)) = &a.phase
            && a.state.scene == Scene::Playing
        {
            let mut list = ss2_ui::DrawList::default();
            picker.draw(&mut list);
            return boxes(&list);
        }
        if let Some(q) = a.menu.question() {
            return yes_no(q.yes, q.no, q.yes_focused);
        }
        if a.menu.shows_options_panel()
            && let Some(panel) = a.menu.options_panel()
        {
            let view = panel.view();
            return (view.entries.iter())
                .map(|e| spot(e.rect, &e.label, e.focused))
                .chain((view.tabs.iter()).map(|t| spot(t.rect, &t.name, t.focused)))
                .chain((view.rows.iter()).map(|r| spot(r.rect, &r.label, r.focused)))
                .chain((view.buttons.iter()).map(|b| spot(b.rect, &b.label, b.focused)))
                .collect();
        }
        (a.menu.item_rects().into_iter())
            .zip(a.menu.item_labels())
            .enumerate()
            .map(|(i, (r, label))| spot(r, label, a.menu.focused() == Some(i)))
            .collect()
    }

    fn step(&mut self, nav: NavInput) {
        let (button, key) = match nav {
            NavInput::Up => (GamepadButton::DPadUp, KeyCode::ArrowUp),
            NavInput::Down => (GamepadButton::DPadDown, KeyCode::ArrowDown),
            NavInput::Left => (GamepadButton::DPadLeft, KeyCode::ArrowLeft),
            _ => (GamepadButton::DPadRight, KeyCode::ArrowRight),
        };
        match self.device {
            Device::Pad => self.button(button),
            Device::Keys => self.key(key),
            Device::Mouse => unreachable!("a mouse has no directions"),
        }
    }

    /// Bring the focus (or the pointer) to `label`; a list the mouse has to scroll is scrolled by the wheel.
    fn go_to(&mut self, label: &str) {
        let device = self.device;
        for tries in 0..120 {
            let spots = self.spots();
            let here = spots.iter().find(|s| s.label == label);
            if device == Device::Mouse {
                if let Some(rect) = here.map(|s| s.rect) {
                    self.point_at(rect);
                    self.frame();
                    return;
                }
                let dy = if tries < 60 { -1.0 } else { 1.0 };
                self.send(InputEvent::Scroll { dx: 0.0, dy });
                self.frame();
            } else {
                if here.is_some_and(|s| s.focused) {
                    return;
                }
                self.step(if tries < 60 {
                    NavInput::Down
                } else if tries % 2 == 0 {
                    NavInput::Right
                } else {
                    NavInput::Up
                });
            }
        }
        panic!(
            "{device:?} does not reach {label:?} among {:?}",
            self.spots()
        );
    }

    fn choose(&mut self, label: &str) {
        self.go_to(label);
        match self.device {
            Device::Pad => self.button(GamepadButton::South),
            Device::Keys => self.key(KeyCode::Enter),
            Device::Mouse => self.mouse(MouseButton::Left),
        }
    }

    fn back(&mut self) {
        match self.device {
            Device::Pad => self.button(GamepadButton::East),
            Device::Keys => self.key(KeyCode::Escape),
            Device::Mouse => self.mouse(MouseButton::Right),
        }
    }

    /// The other action of a screen, that its button bar shows; `key` is the one the bar names.
    fn side(&mut self, side: Side, key: KeyCode) {
        match self.device {
            Device::Pad => self.button(match side {
                Side::First => GamepadButton::West,
                Side::Second => GamepadButton::North,
            }),
            Device::Keys => self.key(key),
            Device::Mouse => self.click(side.rect()),
        }
    }

    /// Finish a name: with a letter more where the device can write one.
    fn name_it(&mut self) {
        match self.device {
            Device::Pad => {
                self.button(GamepadButton::South);
                self.button(GamepadButton::Start);
            }
            Device::Keys => {
                self.send(InputEvent::Text("q".into()));
                self.key(KeyCode::Enter);
            }
            Device::Mouse => {
                let ok = self.spots()[0].rect;
                self.click(ok);
            }
        }
    }

    /// Get out of a level in play to its menu.
    fn pause(&mut self) {
        assert!(self.a.is_playing(), "{:?}", self.device);
        match self.device {
            Device::Pad => self.button(GamepadButton::Start),
            Device::Keys => self.key(KeyCode::Escape),
            Device::Mouse => self.mouse(MouseButton::Back),
        }
        assert_eq!(self.a.menu.screen(), ScreenId::PauseOriginal);
        assert!(!self.a.is_playing(), "{:?}", self.device);
    }

    fn at_title(&self) -> bool {
        self.a.state.scene == Scene::Menu
            && self.a.menu.screen() == ScreenId::Title
            && self.a.coop_screen.is_none()
            && self.a.profile_screen.is_none()
            && self.a.slots.is_none()
            && self.a.setup.is_none()
            && self.a.menu.question().is_none()
    }
}

/// An app with a place for profiles and saves of its own.
fn with_profiles(tmp: &std::path::Path) -> App {
    let (config, saves) = (tmp.join("config"), tmp.join("saves"));
    let mut a = app();
    a.settings_path = Some(config.join("settings.toml"));
    a.options_path = Some(config.join("options.toml"));
    a.bindings_path = Some(config.join("bindings.toml"));
    a.save_dir = Some(saves.clone());
    a.profiles = Some(crate::profiles::ProfileStore::open(&config, &saves));
    a
}

fn names(a: &App) -> usize {
    (a.profile_screen.as_ref()).map_or(0, |s| ProfileScreen::names(s).len())
}

/// Through the menus and back, then a game, everything over it, and out.
fn walk(device: Device) {
    let tmp = tempfile::tempdir().unwrap();
    let mut p = Player::new(with_profiles(tmp.path()), device);
    p.frame();

    // The profiles: a new one, named, and gone again.
    p.choose("SINGLE PLAYER");
    assert_eq!(names(&p.a), 1);
    p.side(Side::First, KeyCode::Insert);
    assert!(p.a.profile_naming(), "{device:?} makes a profile");
    p.name_it();
    assert_eq!(names(&p.a), 2, "{device:?} names it");
    let second = p.a.profile_screen.as_ref().unwrap().names()[1].clone();
    if device == Device::Mouse {
        p.side(Side::Second, KeyCode::Delete);
        p.choose(&second);
    } else {
        p.go_to(&second);
        p.side(Side::Second, KeyCode::Delete);
    }
    p.choose("yes");
    assert_eq!(names(&p.a), 1, "{device:?} deletes a profile");
    let first = p.a.profile_screen.as_ref().unwrap().names()[0].clone();
    p.back();
    assert!(p.at_title(), "{device:?} leaves the profiles");

    // The single player screens, with the set-up behind the difficulty.
    p.choose("SINGLE PLAYER");
    p.choose(&first);
    assert_eq!(p.a.menu.screen(), ScreenId::SingleNew);
    p.choose("LOAD GAME");
    assert!(p.a.slots.is_some());
    p.back();
    assert!(p.a.slots.is_none(), "{device:?} leaves an empty list");
    p.choose("NEW GAME");
    assert_eq!(p.a.menu.screen(), ScreenId::Difficulty);
    p.side(Side::First, KeyCode::F1);
    assert!(p.a.setup.is_some(), "{device:?} opens the set-up");
    p.choose("SELECT LEVEL");
    assert!(matches!(p.a.phase, Some(Phase::Picking(_))));
    p.choose("Test room");
    assert!(p.a.setup.is_some(), "{device:?} picks a level");
    p.back();
    assert!(p.a.setup.is_none(), "{device:?} leaves the set-up");
    p.back();
    assert!(p.at_title(), "{device:?} leaves the level list");

    // The lists of the main menu.
    for (row, mode) in [
        ("PLAY DEMOS", SlotMode::Demos),
        ("SELECT MOD", SlotMode::Mods),
        ("EXTRAS", SlotMode::Movies),
    ] {
        p.choose(row);
        assert_eq!(p.a.slots.as_ref().map(SlotScreen::mode), Some(mode));
        p.back();
        assert!(p.at_title(), "{device:?} leaves {row}");
    }
    p.choose("ABOUT");
    assert_eq!(p.a.menu.screen(), ScreenId::About);
    p.back();
    p.choose("QUIT");
    p.choose("no");
    assert!(p.at_title() && !p.a.exit, "{device:?} answers no");

    // The profile's page of settings: every page of it opens and leaves.
    p.choose("PROFILE SETTINGS");
    p.choose(&first);
    let links: Vec<String> = p.spots().into_iter().map(|s| s.label).collect();
    assert!(links.len() > 3, "{links:?}");
    for link in links {
        p.choose(&link);
        if p.a.profile_naming() {
            p.name_it();
        } else if (p.a.profile_screen.as_ref()).is_some_and(|s| s.view().notice.is_some()) {
            p.choose("ok");
        } else {
            p.back();
        }
        assert!(
            (p.a.profile_screen.as_ref()).is_some_and(ProfileScreen::in_settings),
            "{device:?} comes back from {link:?}"
        );
        if !p.spots().iter().any(|s| s.label == link) {
            panic!("{device:?}: the page of settings is not back after {link:?}");
        }
    }
    p.back();
    // One of the links was "change name".
    let first = p.a.profile_screen.as_ref().unwrap().names()[0].clone();
    p.back();
    assert!(p.at_title(), "{device:?} leaves the page of settings");

    // The options: every page opens and leaves, and a value changes.
    p.choose("OPTIONS");
    let pages: Vec<String> = p.spots().into_iter().map(|s| s.label).collect();
    assert!(pages.len() > 3, "{pages:?}");
    for page in &pages {
        p.choose(page);
        let rows = p.spots();
        assert!(!rows.is_empty(), "{device:?}: {page} has something");
        p.back();
        if p.a.menu.question().is_some() {
            p.choose("no");
        }
        let again: Vec<String> = p.spots().into_iter().map(|s| s.label).collect();
        assert_eq!(again, pages, "{device:?} comes back from {page}");
    }
    p.back();
    assert!(p.at_title(), "{device:?} leaves the options");

    // The multiplayer screens.
    p.choose("MULTIPLAYER");
    assert!(p.a.coop_screen.is_some());
    let links: Vec<String> = p.spots().into_iter().map(|s| s.label).collect();
    for link in &links {
        p.choose(link);
        for _ in 0..3 {
            if p.a.coop_screen.is_none() || p.spots().into_iter().map(|s| s.label).eq(links.clone())
            {
                break;
            }
            p.back();
        }
        if p.a.coop_screen.is_none() {
            p.choose("MULTIPLAYER");
        }
    }
    p.back();
    assert!(p.at_title(), "{device:?} leaves the multiplayer screen");

    // A game: loading can be left, and played.
    p.choose("SINGLE PLAYER");
    p.choose(&first);
    p.choose("NEW GAME");
    p.choose("NORMAL");
    assert!(matches!(p.a.phase, Some(Phase::Loading(_))));
    p.wait_for_play();
    p.pause();
    p.back();
    assert!(p.a.is_playing(), "{device:?} goes on");
    p.pause();
    p.choose("SAVE GAME");
    p.choose("NEW SAVE");
    p.name_it();
    crate::save_writer::flush();
    p.wait("the save", |a| {
        a.is_playing()
            || a.slots.is_none()
            || (a.slots.as_ref()).is_some_and(|s| s.view().rows.len() > 1)
    });
    while p.a.slots.is_some() {
        p.back();
    }
    if p.a.is_playing() {
        p.pause();
    }
    p.choose("OPTIONS");
    p.back();
    assert_eq!(p.a.menu.screen(), ScreenId::PauseOriginal);
    p.choose("LOAD GAME");
    let save = p.spots()[0].label.clone();
    p.choose(&save);
    if p.a.slots.as_ref().is_some_and(SlotScreen::asking) {
        p.choose("yes");
    }
    p.wait_for_play();

    // The statistics are read and left with either press.
    p.a.show_statistics(None);
    p.frame();
    super::tests::grace_over(&mut p.a);
    p.back();
    assert!(p.a.level_end.is_none(), "{device:?} leaves the statistics");
    p.pause();
    p.choose("QUIT");
    p.choose("yes");
    assert!(p.at_title(), "{device:?} leaves the game");

    // Waiting for the host of a co-op game.
    p.a.coop_wait = true;
    p.back();
    p.frame();
    assert!(!p.a.coop_wait && p.at_title(), "{device:?} stops waiting");
}

#[test]
fn a_pad_alone_reaches_and_leaves_every_screen() {
    walk(Device::Pad);
}

#[test]
fn the_keyboard_alone_reaches_and_leaves_every_screen() {
    walk(Device::Keys);
}

#[test]
fn the_mouse_alone_reaches_and_leaves_every_screen() {
    walk(Device::Mouse);
}

/// The first start: the game's folder found, looked at and taken, with each device.
#[test]
fn each_device_alone_gets_through_the_first_start() {
    for device in [Device::Pad, Device::Keys, Device::Mouse] {
        let tmp = tempfile::tempdir().unwrap();
        let opened: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let mut p = Player::new(app_choosing(tmp.path(), &opened), device);
        let settled = |a: &App| !a.wizard.as_ref().is_some_and(WizardScene::busy);
        // Out of it without a choice.
        p.choose("CHOOSE GAME FOLDER");
        assert!(p.a.wizard.is_some());
        p.wait("the search", settled);
        for _ in 0..3 {
            if p.a.wizard.is_some() {
                p.back();
            }
        }
        assert!(p.a.wizard.is_none() && !p.a.exit, "{device:?} leaves it");
        p.choose("CHOOSE GAME FOLDER");
        p.wait("the search", settled);
        let install = p.spots()[0].label.clone();
        p.choose(&install);
        p.wait("the look at the folder", settled);
        let take = p.spots()[0].label.clone();
        p.choose(&take);
        p.wait("the menu", |a| a.wizard.is_none());
        assert_eq!(opened.lock().unwrap().len(), 1, "{device:?} takes it");
    }
}

/// What lies over a level in play: Netricsa's page, the chat of a co-op game and the end of the last life.
fn play(device: Device) {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    let mut p = Player::new(a, device);
    p.wait_for_play();

    // Netricsa's page. The mouse has no button for it by default, but once it is open the mouse works it.
    match device {
        Device::Pad => p.button(GamepadButton::Select),
        Device::Keys => p.key(KeyCode::Tab),
        Device::Mouse => p.a.toggle_netricsa(),
    }
    assert!(p.a.netricsa_open(), "{device:?} opens the page");
    assert!(!p.a.hud.netricsa_description());
    match device {
        Device::Pad => p.button(GamepadButton::West),
        Device::Keys => p.key(KeyCode::E),
        Device::Mouse => p.mouse(MouseButton::Left),
    }
    assert!(p.a.hud.netricsa_description(), "{device:?} turns the box");
    p.back();
    assert!(!p.a.netricsa_open() && p.a.is_playing(), "{device:?}");

    // The chat: the pad writes on the keyboard of the screen and goes on playing with its sticks.
    if device != Device::Mouse {
        p.a.coop = Some(client());
        match device {
            Device::Pad => p.button(GamepadButton::DPadRight),
            _ => p.key(KeyCode::T),
        }
        assert!(p.a.chat.is_open(), "{device:?} opens the chat");
        if device == Device::Pad {
            p.button(GamepadButton::DPadRight);
            p.button(GamepadButton::South);
            assert!(!p.a.hud.netricsa_open() && p.a.pad_in_use);
            p.button(GamepadButton::East);
        } else {
            p.send(InputEvent::Text("hi".into()));
            p.key(KeyCode::Escape);
        }
        assert!(!p.a.chat.is_open(), "{device:?} drops the line");
        assert!(p.a.is_playing(), "the press that closed it paused nothing");
        p.a.coop = None;
    }

    // The last life is over: the game's own menu, and on from it.
    force_game_over(&mut p.a);
    p.frame();
    match device {
        Device::Pad => p.button(GamepadButton::Start),
        Device::Keys => p.key(KeyCode::Escape),
        Device::Mouse => p.mouse(MouseButton::Back),
    }
    assert_eq!(p.a.menu.screen(), ScreenId::GameOver, "{device:?}");
    p.choose("CONTINUE PLAYING");
    p.choose("yes");
    assert!(p.a.is_playing(), "{device:?} plays on");
}

/// T10-211: whatever opens Netricsa's page closes it: a button of the mouse, and a trigger that is pulled a little further on the way.
#[test]
fn what_opens_netricsas_page_closes_it() {
    let mut p = in_the_test_room();
    let rows = p.a.controls.keys().clone().with_rows(|id| {
        if id == controls::row_id(controls::DISPLAY_NETRICSA) {
            Some("Mouse Button 3".to_owned())
        } else if id == controls::pad_row_id(controls::DISPLAY_NETRICSA) {
            Some("Left Trigger".to_owned())
        } else {
            None
        }
    });
    p.a.controls.set_keys(rows);
    for open in [true, false] {
        for pressed in [true, false] {
            p.send(InputEvent::MouseButton {
                button: MouseButton::Middle,
                pressed,
            });
        }
        assert_eq!(p.a.netricsa_open(), open, "the wheel's button");
    }
    for open in [true, false, true, false] {
        for value in [0.7, 0.9, 1.0, 0.8] {
            p.send(stick(0, GamepadAxis::LeftTrigger, value));
            assert_eq!(p.a.netricsa_open(), open, "pulled to {value}");
        }
        p.send(stick(0, GamepadAxis::LeftTrigger, 0.0));
        assert_eq!(p.a.netricsa_open(), open, "let go");
    }
}

/// T08-185: while a line is written a click or a turn of the wheel is nothing in the game; afterwards it is again.
#[test]
fn a_click_while_writing_is_no_shot() {
    let mut p = in_the_test_room();
    p.a.coop = Some(client());
    p.a.chat.open();
    let click = |pressed| InputEvent::MouseButton {
        button: MouseButton::Left,
        pressed,
    };
    p.send(click(true));
    assert!(!p.a.controls.fire_held());
    p.send(click(false));
    p.a.chat.close();
    p.send(click(true));
    assert!(p.a.controls.fire_held());
}

/// T10-211: a guest who opens the list of saved games reads at once that only the host can use it.
#[test]
fn a_guest_is_told_at_once_that_only_the_host_saves() {
    let mut p = in_the_test_room();
    p.a.coop = Some(client());
    for mode in [SlotMode::Save, SlotMode::Load] {
        p.a.open_slots(mode);
        let said = p.a.slots.as_ref().and_then(|s| s.message());
        assert!(
            said.is_some_and(|s| s.contains("only the host")),
            "{said:?}"
        );
        p.a.close_slots();
    }
}

/// T10-211: behind a menu of a co-op game the world goes on, and the picture's clock with it; a scene closes Netricsa's page.
#[test]
fn a_co_op_scene_goes_on_behind_a_menu_and_closes_netricsas_page() {
    let mut p = in_the_test_room();
    p.a.coop = Some(client());
    let clock = |a: &App| match &a.phase {
        Some(Phase::Playing(playing)) => playing.animation_time,
        _ => panic!("playing"),
    };
    p.a.toggle_netricsa();
    let before = clock(&p.a);
    p.frame();
    p.frame();
    assert!(clock(&p.a) > before, "the clock goes on");
    assert!(p.a.netricsa_open());
    let Some(Phase::Playing(playing)) = &mut p.a.phase else {
        panic!("playing");
    };
    crate::cutscene_view::tests::camera_that_plays(playing.session.gameplay_mut());
    p.frame();
    assert!(!p.a.netricsa_open(), "the scene is watched");
}

fn client() -> crate::coop_app::CoopApp {
    let args = crate::coop_runtime::CoopArgs {
        role: crate::coop_runtime::CoopRole::Client {
            addr: "127.0.0.1:9".into(),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    crate::coop_app::CoopApp::start(&args, "").unwrap()
}

#[test]
fn a_pad_alone_works_what_lies_over_a_level() {
    play(Device::Pad);
}

#[test]
fn the_keyboard_alone_works_what_lies_over_a_level() {
    play(Device::Keys);
}

#[test]
fn the_mouse_alone_works_what_lies_over_a_level() {
    play(Device::Mouse);
}

fn in_the_test_room() -> Player {
    let mut a = app();
    a.start_level = Some(TEST_ROOM_ID.to_string());
    let mut p = Player::new(a, Device::Pad);
    p.wait_for_play();
    p
}

fn stick(pad: u32, axis: GamepadAxis, value: f32) -> InputEvent {
    InputEvent::GamepadAxis {
        pad: GamepadId(pad),
        axis,
        value,
    }
}

/// Where the player's feet are.
fn feet(p: &Player) -> Vec3 {
    match &p.a.phase {
        Some(Phase::Playing(playing)) => playing.session.feet(),
        _ => panic!("not playing"),
    }
}

/// How far the player gets in half a second.
fn walked(p: &mut Player) -> f32 {
    let from = feet(p);
    for _ in 0..30 {
        p.frame();
    }
    let gone = feet(p) - from;
    gone.x.hypot(gone.z)
}

/// A pad says where its stick is only when it moves: one held through a pause goes on walking after it, and half a push
/// walks at half the pace.
#[test]
fn a_stick_walks_as_far_as_it_is_pushed_and_on_after_a_pause() {
    let mut p = in_the_test_room();
    p.send(stick(0, GamepadAxis::LeftStickY, 0.5));
    p.frame();
    walked(&mut p);
    let half = walked(&mut p);
    p.pause();
    p.back();
    assert!(p.a.is_playing());
    walked(&mut p);
    let after = walked(&mut p);
    assert!(half > 0.5, "{half}");
    assert!((after - half).abs() < 0.2 * half, "{half} then {after}");
    p.send(stick(0, GamepadAxis::LeftStickY, -1.0));
    walked(&mut p);
    let full = walked(&mut p);
    assert!((full - 2.0 * half).abs() < 0.3 * half, "{half} of {full}");
}

/// The screen is kept on for what is watched with the hands off everything, and only while it is in front (T03-113).
#[test]
fn a_wait_for_the_others_is_watched_and_a_level_that_stands_is_not() {
    let mut p = in_the_test_room();
    p.a.window_focused = true;
    assert!(p.a.is_playing() && !p.a.is_watched());
    p.a.coop_wait = true;
    assert!(p.a.is_watched());
    p.a.minimised = true;
    assert!(!p.a.is_watched());
    p.a.minimised = false;
    p.a.window_focused = false;
    assert!(!p.a.is_watched());
}

/// T03-168: a phone's screen may go dark over a paused level, and over no level that goes on or that others are in.
#[test]
fn a_paused_level_stands_and_one_in_play_or_waited_for_does_not() {
    let mut p = in_the_test_room();
    assert!(!p.a.stands());
    p.a.pause_if_playing();
    assert!(p.a.stands());
    p.a.coop_wait = true;
    assert!(!p.a.stands());
}

/// The pad in the player's hands is pulled out: the game waits, nothing stays held, and a pad put in later goes on. Another
/// pad on the table says nothing, not even by leaving.
#[test]
fn the_players_pad_pulled_out_pauses_and_another_goes_on() {
    let mut p = in_the_test_room();
    p.send(stick(0, GamepadAxis::LeftStickY, 1.0));
    p.send(stick(0, GamepadAxis::RightTrigger, 1.0));
    p.frame();
    assert!(p.a.controls.fire_held());
    p.send(InputEvent::GamepadDisconnected(GamepadId(3)));
    p.frame();
    assert!(p.a.is_playing() && p.a.controls.fire_held());
    p.send(InputEvent::GamepadDisconnected(GamepadId(0)));
    assert!(!p.a.is_playing(), "the game waits");
    assert_eq!(p.a.menu.screen(), ScreenId::PauseOriginal);
    assert!(!p.a.pad_in_use);
    p.frame();
    for pressed in [true, false] {
        p.send(InputEvent::GamepadButton {
            pad: GamepadId(1),
            button: GamepadButton::Start,
            pressed,
        });
    }
    assert!(p.a.is_playing(), "the pad put in goes on");
    assert!(!p.a.controls.fire_held());
    assert_eq!(p.a.controls.frame(0.016).movement, Vec3::ZERO);
    // With the keyboard in use a pad that goes says nothing.
    p.send(InputEvent::Key {
        key: KeyCode::W,
        pressed: true,
        repeat: false,
    });
    p.send(InputEvent::GamepadDisconnected(GamepadId(1)));
    assert!(p.a.is_playing());
}

/// The mouse pointer goes while a pad is used. A nudged mouse neither brings it back nor takes the focus; a moved one does
/// both, and what is asked of the window follows.
#[test]
fn the_pointer_hides_from_the_pad_and_a_nudged_mouse_changes_nothing() {
    let mut p = Player::new(app(), Device::Pad);
    p.frame();
    assert!(p.a.pointer_shown.get());
    p.step(NavInput::Down);
    assert_eq!(p.a.menu.focused(), Some(1));
    assert!(!p.a.pointer_shown.get() && p.a.pad_in_use);
    let rects = p.a.menu.item_rects();
    let at = |x: f32| InputEvent::CursorMoved {
        x: rects[2].x + x,
        y: rects[2].y + 20.0,
    };
    p.send(at(50.0));
    p.send(at(53.0));
    p.send(at(48.0));
    assert_eq!(p.a.menu.focused(), Some(1), "the focus stays");
    assert!(!p.a.pointer_shown.get());
    p.send(at(70.0));
    assert!(p.a.pointer_shown.get() && !p.a.pad_in_use);
    assert_eq!(p.a.menu.focused(), Some(2), "the mouse has it now");
    // In play a mouse that moves is no reason to change the prompts.
    p.step(NavInput::Down);
    assert!(p.a.pad_in_use);
    p.send(InputEvent::MouseMotion { dx: 30.0, dy: 0.0 });
    assert!(p.a.pad_in_use);
}

/// A direction held in play, or pressed to skip a movie, is not the next menu's; a press in a menu does nothing in the
/// level it goes back to.
#[test]
fn no_press_falls_through_to_the_next_screen() {
    let mut p = in_the_test_room();
    let down = |pressed| InputEvent::GamepadButton {
        pad: GamepadId(0),
        button: GamepadButton::DPadDown,
        pressed,
    };
    p.send(down(true));
    p.frame();
    p.pause();
    let focus = p.a.menu.focused();
    // Every frame: a focus that goes round the whole menu is back where it was.
    for _ in 0..60 {
        p.frame();
        assert_eq!(p.a.menu.focused(), focus, "it was pressed for the game");
    }
    p.send(down(false));
    p.send(down(true));
    assert_ne!(p.a.menu.focused(), focus, "a new press is the menu's");
    p.send(down(false));
    p.choose("CONTINUE PLAYING");
    assert!(p.a.is_playing());
    let input = p.a.controls.frame(0.016);
    assert!(!input.jump && !input.fire && !input.use_object);
}

/// What comes up by itself out of play is not left by a button of play: the right mouse button is the secondary fire of a
/// player who is still shooting as the level ends, the pad's B is his crouch. A guest would be out of the co-op game.
#[test]
fn a_button_of_play_leaves_neither_a_loading_level_nor_the_host() {
    let pad = |button| InputEvent::GamepadButton {
        pad: GamepadId(0),
        button,
        pressed: true,
    };
    let mouse = |button| InputEvent::MouseButton {
        button,
        pressed: true,
    };
    let leaves = [pad(GamepadButton::Start), mouse(MouseButton::Back)];
    for leave in leaves {
        for guest in [false, true] {
            let mut a = app();
            a.start_loading(TEST_ROOM_ID);
            a.state.scene = Scene::Playing;
            a.coop = guest.then(client);
            for input in [mouse(MouseButton::Right), pad(GamepadButton::East)] {
                a.event(PlatformEvent::Input(input.clone()));
                assert!(matches!(a.phase, Some(Phase::Loading(_))));
                assert!(a.coop_leave.is_none(), "{input:?}");
            }
            a.event(PlatformEvent::Input(leave.clone()));
            assert_eq!(a.coop_leave.is_some(), guest, "{leave:?}");
            assert_eq!(matches!(a.phase, Some(Phase::Loading(_))), guest);
        }
    }
    // The statistics of a guest: the first press goes on, and then it waits for the host.
    let mut p = in_the_test_room();
    p.a.coop = Some(client());
    let Some(Phase::Playing(playing)) = &p.a.phase else {
        panic!("not in the room");
    };
    let end = LevelEnd::new(&playing.session, 60, Some("next".to_owned()));
    p.a.level_end = Some(end);
    super::tests::grace_over(&mut p.a);
    for _ in 0..4 {
        p.a.event(PlatformEvent::Input(mouse(MouseButton::Right)));
        assert!(p.a.waits_for_host() && p.a.coop_leave.is_none());
    }
    p.a.event(PlatformEvent::Input(pad(GamepadButton::East)));
    assert!(p.a.coop_leave.is_some(), "its bar says B");
}

/// The quick-load key works from the pause menu, but not where the player bound it to a key the menus go by.
#[test]
fn a_quick_load_key_among_the_menus_keys_leaves_the_menus_theirs() {
    let mut a = app();
    let rows = a.controls.keys().clone().with_rows(|id| {
        (id == controls::row_id(controls::QUICK_LOAD)).then(|| "Arrow Down".to_owned())
    });
    a.controls.set_keys(rows);
    assert!(
        a.controls
            .is_bound(controls::QUICK_LOAD, Binding::Key(KeyCode::ArrowDown))
    );
    a.start_level = Some(TEST_ROOM_ID.to_string());
    let mut p = Player::new(a, Device::Keys);
    p.wait_for_play();
    p.pause();
    let focus = p.a.menu.focused();
    p.key(KeyCode::ArrowDown);
    assert_eq!(p.a.menu.screen(), ScreenId::PauseOriginal);
    assert_ne!(p.a.menu.focused(), focus);
}

/// T10-216: a key or button whose name is a word has one in German and in Russian, and the prompts say it.
#[test]
fn a_prompt_names_a_key_in_the_language_of_the_game() {
    // The same on a German keyboard, or the letter that an Xbox pad has on the button.
    let same = [
        "Enter",
        "Escape",
        "Tab",
        "Num Enter",
        "Num Lock",
        "Num Slash",
        "Slash",
        "Pause",
        "Pad A",
        "Pad B",
        "Pad X",
        "Pad Y",
        "Pad Back",
    ];
    for name in crate::controls::every_name() {
        let word = name.chars().filter(char::is_ascii_alphabetic).count() > 2;
        let number = name.starts_with("Num ") && name.len() == 5;
        if word && !number && !same.contains(&name) {
            assert!(ss2_ui::key_words::WORDS.contains(&name), "{name}");
        }
    }
    let keys = crate::controls::KeyMap::standard();
    let said =
        |hand| [controls::JUMP, controls::FIRE].map(|action| keys.prompt_name(action, hand, ""));
    ss2_ui::key_words::set_strings(&ss2_ui::l10n::own_table("deu"));
    assert_eq!(said(InHand::Keys), ["Leertaste", "Maustaste 1"]);
    assert_eq!(said(InHand::Finger), ["SPRINGEN", "FEUER"]);
    assert_eq!(said(InHand::Pad)[1], "Trigger rechts");
    ss2_ui::key_words::set_strings(&ss2_ui::l10n::own_table("rus"));
    assert_eq!(said(InHand::Keys), ["Пробел", "Кнопка мыши 1"]);
    // What is stored stays.
    assert_eq!(keys.names(controls::JUMP), ["Space"]);
}

/// The prompts of a level name the button of the device in hand, and change with it at once.
#[test]
fn a_prompt_names_the_button_of_the_device_in_hand() {
    let keys = crate::controls::KeyMap::standard();
    assert_eq!(keys.prompt_name(controls::USE, InHand::Pad, "E"), "Pad X");
    // T10-207: said by its own name, stored by the one it always had.
    ss2_ui::pad_words::with_playstation(true, || {
        assert_eq!(keys.prompt_name(controls::USE, InHand::Pad, "E"), "Square");
        assert_eq!(keys.prompt_name(controls::USE, InHand::Keys, "E"), "E");
        assert_eq!(keys.pad_names(controls::USE), ["Pad X"]);
    });
    assert_eq!(keys.prompt_name(controls::USE, InHand::Keys, "E"), "E");
    // T03-112: a phone has no E; its button is meant. A pad attached to it comes before the screen.
    let hand = InHand::of(true, false);
    assert_eq!(keys.prompt_name(controls::USE, hand, "E"), "USE");
    let hand = InHand::of(true, true);
    assert_eq!(keys.prompt_name(controls::USE, hand, "E"), "Pad X");
    // An action the pad has no button for is named by its key.
    assert_eq!(keys.prompt_name(controls::FLY, InHand::Pad, "L"), "L");
}

// -----------------------------------------------------------------------------------------------------------------------------
// T03-106: every menu with a finger

/// Units of the canvas to the millimetre on the phone of the task: 395 pixels to the inch, a canvas at scale 1.
const UNITS_PER_MM: f32 = 395.0 / 25.4;

/// What a thumb needs, in millimetres.
const LEAST_MM: f32 = 7.0;

/// A player with the touch controls on, on a phone.
fn with_a_finger(tmp: &std::path::Path) -> Player {
    let mut p = Player::new(with_profiles(tmp), Device::Mouse);
    p.a.touch_prefs.enabled = true;
    p.a.ppi = Some(395.0);
    p.frame();
    assert!(
        ss2_ui::finger::press()
            .is_some_and(|u| (u / UNITS_PER_MM - ss2_ui::finger::AIM_MM).abs() < 0.01),
        "the menus are laid out for a finger: {:?}",
        ss2_ui::finger::press()
    );
    p
}

/// What a screen offers a thumb: (screen, label, height and width in millimetres).
type Table = Vec<(String, String, f32, f32)>;

impl Player {
    /// Write down what can be pressed on the screen on top, and make sure no two things are under one thumb.
    fn measure(&self, screen: &str, table: &mut Table) -> Vec<Spot> {
        let spots: Vec<Spot> = self
            .spots()
            .into_iter()
            .filter(|s| s.rect.h > 0.5)
            .collect();
        for s in &spots {
            table.push((
                screen.to_owned(),
                s.label.clone(),
                s.rect.h / UNITS_PER_MM,
                s.rect.w / UNITS_PER_MM,
            ));
        }
        for (i, a) in spots.iter().enumerate() {
            for b in &spots[i + 1..] {
                let (x, y) = (
                    (a.rect.x + a.rect.w).min(b.rect.x + b.rect.w) - a.rect.x.max(b.rect.x),
                    (a.rect.y + a.rect.h).min(b.rect.y + b.rect.h) - a.rect.y.max(b.rect.y),
                );
                assert!(
                    x <= 0.5 || y <= 0.5,
                    "{screen}: {:?} and {:?} are under one thumb ({:?} {:?})",
                    a.label,
                    b.label,
                    a.rect,
                    b.rect
                );
            }
        }
        spots
    }

    /// The bar's buttons of a screen.
    fn bar(&self, screen: &str, table: &mut Table) {
        for (what, r) in [
            ("bar: first", Side::First.rect()),
            ("bar: second", Side::Second.rect()),
        ] {
            table.push((
                screen.to_owned(),
                what.to_owned(),
                r.h / UNITS_PER_MM,
                r.w / UNITS_PER_MM,
            ));
        }
    }

    /// Press `label` with a finger: when it is out of sight the page is first dragged to it.
    fn tap(&mut self, label: &str) {
        for tries in 0..80 {
            if let Some(s) = self
                .spots()
                .iter()
                .find(|s| s.label == label && s.rect.h > 0.5)
            {
                let rect = s.rect;
                self.click(rect);
                return;
            }
            self.drag(if tries < 40 { -90.0 } else { 90.0 });
        }
        panic!("a finger does not reach {label:?} among {:?}", self.spots());
    }

    /// Drag the page the finger is on by `dy` canvas units (negative: up, the rows go up) as the touch input does.
    fn drag(&mut self, dy: f32) {
        self.a.pan_menu_list(dy);
        self.frame();
    }

    /// Every label the screen shows at some point while it is dragged from its top to its end.
    fn all_seen(&mut self, screen: &str, table: &mut Table) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..60 {
            self.drag(60.0);
        }
        for _ in 0..120 {
            for s in self.measure(screen, table) {
                if !seen.contains(&s.label) {
                    seen.push(s.label);
                }
            }
            self.drag(-60.0);
        }
        for _ in 0..60 {
            self.drag(60.0);
        }
        seen
    }
}

#[test]
fn with_a_finger_every_menu_has_things_a_thumb_can_press() {
    let tmp = tempfile::tempdir().unwrap();
    let mut p = with_a_finger(tmp.path());
    let mut table = Table::new();

    // The title: ten lines, some of them out of sight but all of them reached by a drag.
    let all: Vec<String> =
        p.a.menu
            .item_labels()
            .iter()
            .map(|l| (*l).to_owned())
            .collect();
    let seen = p.all_seen("title", &mut table);
    for label in &all {
        assert!(
            seen.contains(label),
            "the title's {label:?} is never in reach: {seen:?}"
        );
    }
    p.bar("title", &mut table);

    // The profiles, the single player screen, the difficulty and the settings behind it.
    p.tap("SINGLE PLAYER");
    assert!(p.a.profile_screen.is_some());
    p.measure("profiles", &mut table);
    p.bar("profiles", &mut table);
    let first = p.a.profile_screen.as_ref().unwrap().names()[0].clone();
    p.tap(&first);
    assert_eq!(p.a.menu.screen(), ScreenId::SingleNew);
    p.measure("single player", &mut table);
    p.tap("NEW GAME");
    assert_eq!(p.a.menu.screen(), ScreenId::Difficulty);
    p.measure("difficulty", &mut table);
    p.click(Side::First.rect());
    assert!(p.a.setup.is_some(), "the bar's F1 opens the set-up");
    let seen = p.all_seen("set-up", &mut table);
    for label in [
        "DIFFICULTY",
        "ENEMY MULTIPLIER",
        "START GAME",
        "SELECT LEVEL",
    ] {
        assert!(seen.iter().any(|l| l == label), "{label:?} not in {seen:?}");
    }
    p.tap("SELECT LEVEL");
    assert!(matches!(p.a.phase, Some(Phase::Picking(_))));
    let seen = p.all_seen("level list", &mut table);
    assert!(seen.iter().any(|l| l == "Test room"), "{seen:?}");
    p.tap("Test room");
    assert!(p.a.setup.is_some());
    // T03-112: these two pages have no button bar, and a finger no Esc: "back" is there for it.
    p.tap("back");
    assert!(p.a.setup.is_none());
    p.tap("back");
    assert!(p.at_title());

    // The questions.
    p.tap("QUIT");
    p.measure("question", &mut table);
    p.tap("no");

    // The options: the hub, and every page of it to its end.
    p.tap("OPTIONS");
    let pages: Vec<String> = p
        .measure("options", &mut table)
        .into_iter()
        .map(|s| s.label)
        .collect();
    assert!(pages.len() > 3, "{pages:?}");
    for page in &pages {
        p.tap(page);
        let name = format!("options: {page}");
        let seen = p.all_seen(&name, &mut table);
        assert!(!seen.is_empty(), "{name}");
        p.back();
        if p.a.menu.question().is_some() {
            p.tap("no");
        }
    }
    p.back();
    assert!(p.at_title());

    // The multiplayer screens.
    p.tap("MULTIPLAYER");
    let links: Vec<String> = p
        .measure("multiplayer", &mut table)
        .into_iter()
        .map(|s| s.label)
        .collect();
    p.bar("multiplayer", &mut table);
    for link in &links {
        p.tap(link);
        if p.a.coop_screen.is_none() {
            p.tap("MULTIPLAYER");
            continue;
        }
        let name = format!("multiplayer: {link}");
        p.all_seen(&name, &mut table);
        p.bar(&name, &mut table);
        for _ in 0..3 {
            if p.spots().into_iter().map(|s| s.label).eq(links.clone()) {
                break;
            }
            p.back();
        }
    }
    p.back();
    assert!(p.at_title());

    // The menus of a level in play.
    p.a.menu.open_pause();
    p.frame();
    p.all_seen("pause", &mut table);
    p.a.menu.open_game_over();
    p.frame();
    p.all_seen("game over", &mut table);
    p.a.menu.open_main();

    // Each thing once, with the least and the most it was seen at.
    let mut once: Vec<(String, String, f32, f32)> = Vec::new();
    for (screen, label, h, w) in table {
        match once
            .iter_mut()
            .find(|(s, l, ..)| *s == screen && *l == label)
        {
            Some(e) => {
                e.2 = e.2.min(h);
                e.3 = e.3.min(w);
            }
            None => once.push((screen, label, h, w)),
        }
    }
    println!(
        "{:<34} {:<30} {:>7} {:>7}",
        "screen", "pressed", "h mm", "w mm"
    );
    for (screen, label, h, w) in &once {
        println!("{screen:<34} {label:<30} {h:>7.1} {w:>7.1}");
    }
    let small: Vec<_> = once
        .iter()
        .filter(|(_, _, h, _)| *h < LEAST_MM - 0.05)
        .collect();
    assert!(small.is_empty(), "under {LEAST_MM} mm: {small:?}");
}

/// Without a finger the menus are as they were.
#[test]
fn without_a_finger_the_title_and_the_options_are_as_they_were() {
    let tmp = tempfile::tempdir().unwrap();
    let mut p = Player::new(with_profiles(tmp.path()), Device::Mouse);
    p.frame();
    assert_eq!(ss2_ui::finger::press(), None);
    let rects = p.a.menu.item_rects();
    assert_eq!(rects.len(), 11);
    let bar = ss2_ui::side_actions::Side::First.rect();
    assert!(
        rects[10].y + rects[10].h <= bar.y,
        "QUIT stands over the button bar"
    );
    for pair in rects.windows(2) {
        assert_eq!(
            pair[1].y - pair[0].y,
            25.0 * 2.25,
            "the title's rows are as far apart as before"
        );
    }
    assert!(!p.a.menu.scrollable());
}

/// T03-112: a finger that taps while the Controls page waits for a key is no left mouse button: bound to it, the button on the
/// screen would fire as well, for it sends the first binding of its action. The tap ends the wait and changes nothing; a
/// real mouse's click is bound as before.
#[test]
fn a_tap_while_a_key_is_waited_for_binds_nothing() {
    let mut p = in_the_test_room();
    p.pause();
    p.device = Device::Mouse;
    for link in ["OPTIONS", "GAME OPTIONS", "CONTROLS", "Jump / up"] {
        p.choose(link);
    }
    assert!(p.a.menu.options_capturing());
    let jump = |p: &Player| p.a.controls.keys().first_name(controls::JUMP, "?");
    assert_eq!(jump(&p), "Space");
    p.a.finger_click = true;
    p.mouse(MouseButton::Left);
    p.a.finger_click = false;
    assert!(!p.a.menu.options_capturing(), "the wait is over");
    assert_eq!(jump(&p), "Space");
    p.choose("Jump / up");
    p.mouse(MouseButton::Left);
    assert_eq!(jump(&p), "Mouse Button 1");
}

/// T03-105: from the options of a paused game the player opens the screen of the touch controls, drags one, and is back on the
/// options with the place kept; Escape keeps the places as they were. T03-151: the same screen makes a control bigger.
#[test]
fn a_finger_arranges_the_touch_controls_over_a_paused_game() {
    use ss2_platform::touch_controls::{TouchButton, TouchPart};
    use ss2_platform_api::TouchPhase;
    let fire = TouchPart::Button(TouchButton::Fire);
    let tmp = tempfile::tempdir().unwrap();
    let mut p = in_the_test_room();
    p.a.touch_prefs.enabled = true;
    p.a.touch_path = Some(tmp.path().join("touch.toml"));
    p.pause();
    p.device = Device::Mouse;
    for link in [
        "OPTIONS",
        "GAME OPTIONS",
        "CONTROLS",
        "MOVE AND RESIZE BUTTONS",
    ] {
        p.choose(link);
    }
    assert!(p.a.touch_editor.is_some());
    let shown = |p: &mut Player| {
        let insets = ss2_platform::system_ui::SafeInsets::default();
        p.a.draw_touch_editor((1280, 720), insets)
    };
    assert!(shown(&mut p));
    let touch = |phase, x, y| InputEvent::Touch { id: 5, phase, x, y };
    let drag = |p: &mut Player| {
        // Where the fire button usually is on a screen this size.
        p.send(touch(TouchPhase::Started, 1157.6, 525.6));
        p.send(touch(TouchPhase::Moved, 640.0, 540.0));
        p.send(touch(TouchPhase::Ended, 640.0, 540.0));
    };
    drag(&mut p);
    p.device = Device::Keys;
    p.key(KeyCode::Escape);
    p.device = Device::Mouse;
    assert!(p.a.touch_editor.is_none() && p.a.touch_prefs.layout.is_empty());
    assert!(!tmp.path().join("touch.toml").exists());
    assert!(p.a.menu.shows_options_panel(), "back on the options");

    p.choose("MOVE AND RESIZE BUTTONS");
    drag(&mut p);
    // The dragged control is the selected one: a tap on the plus button makes it a tenth bigger.
    let plus = {
        let editor = p.a.touch_editor.as_ref().unwrap();
        let b = editor
            .panel()
            .into_iter()
            .find(|b| b.button == ss2_platform::touch_edit::EditButton::Bigger)
            .unwrap();
        (b.at.x + b.size.0 / 2.0, b.at.y + b.size.1 / 2.0)
    };
    p.send(touch(TouchPhase::Started, plus.0, plus.1));
    p.send(touch(TouchPhase::Ended, plus.0, plus.1));
    assert!(p.a.touch_prefs.layout.is_empty(), "not before it is done");
    p.device = Device::Pad;
    p.button(GamepadButton::South);
    p.device = Device::Mouse;
    assert!(p.a.touch_editor.is_none());
    let (x, y) = p.a.touch_prefs.layout.get(fire).unwrap();
    assert!((x - 0.5).abs() < 1e-3 && (y - 0.75).abs() < 1e-3, "{x} {y}");
    let text = std::fs::read_to_string(tmp.path().join("touch.toml")).unwrap();
    assert!(text.contains("fire = [0.5, 0.75]"), "{text}");
    assert_eq!(p.a.touch_prefs.layout.size_of(fire), Some(1.1));
    assert!(
        text.contains("[sizes]") && text.contains("fire = 1.1"),
        "{text}"
    );
    // It closes by itself when the options are gone.
    p.choose("MOVE AND RESIZE BUTTONS");
    p.a.menu.open_main();
    assert!(!shown(&mut p) && p.a.touch_editor.is_none());
}

/// T03-111: whoever plays on a phone with a gamepad has no use for the buttons on the screen. They go with the pad's first
/// press and a hand that lies on the screen does not call them back. The finger that does is tracked as it lands (T03-144).
#[test]
fn the_touch_controls_go_while_a_pad_is_used_and_a_finger_brings_them_back() {
    use ss2_platform_api::TouchPhase;
    let mut p = in_the_test_room();
    p.a.touch_prefs.enabled = true;
    let touch = |phase| InputEvent::Touch {
        id: 0,
        phase,
        x: 1157.6,
        y: 525.6,
    };
    p.send(touch(TouchPhase::Started));
    p.send(touch(TouchPhase::Ended));
    assert!(p.a.shows_touch_controls());
    p.send(stick(7, GamepadAxis::LeftStickY, 1.0));
    assert!(!p.a.shows_touch_controls(), "the pad is in the hands");
    walked(&mut p);
    assert!(walked(&mut p) > 1.0, "and walks");
    p.send(touch(TouchPhase::Moved));
    p.send(touch(TouchPhase::Ended));
    assert!(!p.a.shows_touch_controls(), "that finger was there before");
    let started = touch(TouchPhase::Started);
    assert!(
        !p.a.follow_device(&started),
        "it shows them, and goes on as a landing"
    );
    assert!(p.a.shows_touch_controls());
    assert!(!p.a.follow_device(&started), "the next one is one too");
    // The pad in the menus: the phone's own controls need not be touched at all.
    p.button(GamepadButton::Start);
    assert!(!p.a.is_playing());
    p.button(GamepadButton::Start);
    assert!(p.a.is_playing() && !p.a.shows_touch_controls());
}

/// T03-144: a finger has no Use key, Enter or left button: a tap on Netricsa's page switches its left box, a drag only scrolls.
#[test]
fn a_tap_on_netricsas_page_switches_the_left_box() {
    use ss2_platform_api::TouchPhase::{Ended, Moved, Started};
    let mut p = in_the_test_room();
    p.a.touch_prefs.enabled = true;
    p.a.toggle_netricsa();
    assert!(p.a.netricsa_open() && !p.a.hud.netricsa_description());
    let touch = |p: &mut Player, id, phase, x, y| {
        p.a.page_finger(id, phase, x, y);
    };
    touch(&mut p, 5, Started, 200.0, 300.0);
    touch(&mut p, 5, Moved, 203.0, 301.0);
    touch(&mut p, 5, Ended, 203.0, 301.0);
    assert!(p.a.hud.netricsa_description(), "a tap switches it");
    touch(&mut p, 5, Started, 200.0, 300.0);
    touch(&mut p, 5, Moved, 200.0, 420.0);
    touch(&mut p, 5, Ended, 200.0, 420.0);
    assert!(p.a.hud.netricsa_description(), "a drag leaves it");
    // A second finger landing on the page does not take the first one's tap away.
    touch(&mut p, 5, Started, 200.0, 300.0);
    touch(&mut p, 6, Started, 900.0, 300.0);
    touch(&mut p, 5, Ended, 200.0, 300.0);
    assert!(!p.a.hud.netricsa_description(), "the first finger tapped");
}

/// T03-161: a player with a touch screen had no way to the score table. A tap shows it, another takes it away, and so does a menu.
#[test]
fn a_tap_on_the_scores_button_shows_the_score_table_until_the_next_one() {
    use ss2_platform::touch_controls::{ShapeKind, TouchButton, TouchControls};
    use ss2_platform_api::TouchPhase;
    let mut p = in_the_test_room();
    p.a.touch_prefs.enabled = true;
    let mut controls = TouchControls::new(p.a.touch_prefs.settings, 1280, 720);
    controls.set_scores(true);
    p.a.touch_controls = Some(controls);
    let tap = |p: &mut Player| {
        let controls = p.a.touch_controls.as_mut().unwrap();
        let at = controls
            .overlay()
            .iter()
            .find(|s| {
                matches!(
                    s.kind,
                    ShapeKind::Button {
                        button: TouchButton::Scores,
                        ..
                    }
                )
            })
            .unwrap()
            .center;
        controls.event(1, TouchPhase::Started, at, 0.0);
        controls.event(1, TouchPhase::Ended, at, 0.1);
        p.a.release_play_touch();
    };
    assert!(!p.a.controls.scoreboard_held());
    tap(&mut p);
    assert!(p.a.controls.scoreboard_held());
    tap(&mut p);
    assert!(!p.a.controls.scoreboard_held());
    tap(&mut p);
    p.a.controls.release_all();
    assert!(!p.a.controls.scoreboard_held(), "a menu takes it away");
}

/// T03-105: a tap on the sprint button switches it, with no key held; without weapons the combo button does nothing.
#[test]
fn a_tap_on_the_sprint_button_switches_sprinting() {
    use ss2_platform::touch::Point;
    use ss2_platform::touch_controls::{ShapeKind, TouchButton, TouchControls};
    use ss2_platform_api::TouchPhase;
    let mut p = in_the_test_room();
    p.a.touch_prefs.enabled = true;
    let mut controls = TouchControls::new(p.a.touch_prefs.settings, 1280, 720);
    controls.set_combo(Some(true));
    p.a.touch_controls = Some(controls);
    let tap = |p: &mut Player, wanted: TouchButton| {
        let controls = p.a.touch_controls.as_mut().unwrap();
        let at: Point = controls
            .overlay()
            .iter()
            .find(|s| matches!(s.kind, ShapeKind::Button { button, .. } if button == wanted))
            .unwrap()
            .center;
        controls.event(1, TouchPhase::Started, at, 0.0);
        p.a.release_play_touch();
    };
    assert!(!p.a.controls.frame(0.01).sprint);
    tap(&mut p, TouchButton::Sprint);
    assert!(p.a.controls.frame(0.01).sprint);
    tap(&mut p, TouchButton::Jump);
    assert!(p.a.controls.frame(0.01).sprint, "until it is tapped again");
    tap(&mut p, TouchButton::Sprint);
    assert!(!p.a.controls.frame(0.01).sprint);
    tap(&mut p, TouchButton::Combo);
    assert!(!p.a.controls.touch_choose_left());
    // The left hand's switch ends with a shot.
    tap(&mut p, TouchButton::LeftHand);
    assert!(p.a.controls.touch_choose_left());
    tap(&mut p, TouchButton::Fire);
    assert!(!p.a.controls.touch_choose_left());
}
