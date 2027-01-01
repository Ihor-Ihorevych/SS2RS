//! Hosting and joining from the menu say what is wrong (T08-145).

use std::sync::mpsc;
use std::time::{Duration, Instant};

use ss2_platform_api::{AppHandler as _, FrameInfo};
use ss2_ui::UiInput;
use ss2_ui::coop_menu::{CoopMenu, CoopRequest};

use super::super::tests::{app, until_playing};
use super::super::{App, PendingJoin, Phase, Scene};
use crate::coop_resolve::Lookup;
use crate::coop_runtime::{CoopArgs, CoopRole};
use crate::play::TEST_ROOM_ID;

fn request(host: bool, address: &str, port: u16) -> CoopRequest {
    CoopRequest {
        host,
        level: TEST_ROOM_ID.into(),
        port,
        max_players: 4,
        difficulty: 2,
        address: address.into(),
        password: String::new(),
        name: "Ann".into(),
        character: 0,
        rules: Vec::new(),
    }
}

/// The menu as the player has it open, with the remembered address.
fn open_menu(a: &mut App) {
    a.open_coop_menu();
    assert!(a.coop_screen.is_some());
}

fn frames(a: &mut App, count: u64) {
    for index in 0..count {
        a.frame(&FrameInfo {
            index: index + 1,
            delta: Duration::from_nanos(16_666_667),
        });
    }
}

fn notice(a: &App) -> Option<String> {
    let screen: &CoopMenu = a.coop_screen.as_ref()?;
    Some(screen.view().notice?.lines.join(" "))
}

/// A host's name whose lookup is held back until the test lets it go. `answer` is what the lookup then finds.
fn held_lookup(
    addr: &str,
    answer: std::io::Result<Vec<std::net::SocketAddr>>,
) -> (Lookup, mpsc::Sender<()>) {
    let (open, wait) = mpsc::channel::<()>();
    let lookup = Lookup::start_with(addr, move |_| {
        let _ = wait.recv();
        answer
    });
    (lookup, open)
}

fn wait_for(a: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done(a) {
        assert!(Instant::now() < until, "never: {what}");
        frames(a, 1);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// T08-145: a port that cannot be opened keeps the player on the settings with a sentence, not in a game that looks hosted.
#[test]
fn a_host_whose_port_is_taken_stays_on_the_settings_and_says_so() {
    // In the tests the host listens on loopback only (`coop_net::LISTEN`).
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let mut a = app();
    open_menu(&mut a);
    a.coop_start(&request(true, "", port));
    assert!(a.coop.is_none(), "no game is hosted");
    assert!(a.phase.is_none(), "no level loads");
    assert!(a.failure.is_none(), "the program does not end");
    assert!(!a.coop_from_menu);
    let screen = a
        .coop_screen
        .as_ref()
        .expect("the co-op screen is still up");
    assert!(screen.hosting_page());
    let said = notice(&a).unwrap();
    assert!(
        said.contains(&format!("Cannot host on port {port}"))
            && said.contains("Choose another port"),
        "{said}"
    );
    // The player chooses another port and hosts: nothing was left behind by the first try.
    drop(taken);
    a.coop_start(&request(true, "", 0));
    assert!(a.coop.as_ref().is_some_and(|c| !c.is_client()));
    assert!(matches!(a.phase, Some(Phase::Loading(_))));
    assert!(a.coop_screen.is_none());
}

/// T08-145: the game opened at the menu is the game the level starts in (the level's start does not open a second one).
#[test]
fn a_host_started_at_the_menu_plays_the_level_in_the_game_it_opened() {
    let mut a = app();
    open_menu(&mut a);
    a.coop_start(&request(true, "", 0));
    until_playing(&mut a);
    let coop = a.coop.as_ref().expect("hosting");
    assert!(coop.is_host());
    let Some(Phase::Playing(playing)) = &a.phase else {
        panic!("playing");
    };
    assert_eq!(playing.session.seated(), [ss2_game::coop::PlayerSlot::HOST]);
    assert!(a.failure.is_none());
}

/// T08-145: joining a name does not wait for the resolver; the screen says it connects, and the connection starts with the answer.
#[test]
fn a_name_is_looked_up_on_a_thread_while_the_screen_says_it_connects() {
    let mut a = app();
    open_menu(&mut a);
    a.coop_start(&request(false, "friend.example", 0));
    assert!(
        a.coop_wait && a.coop.is_none(),
        "waiting, with no connection yet"
    );
    assert_eq!(a.state.scene, Scene::Playing);
    assert_eq!(
        a.coop_banner(),
        Some(("Connecting to friend.example:25600...".to_owned(), true))
    );
    // The resolver is held back; the frames go on.
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let remote = free.local_addr().unwrap();
    let answer = Ok(vec![
        (std::net::Ipv6Addr::LOCALHOST, remote.port()).into(),
        remote,
    ]);
    let (lookup, open) = held_lookup("friend.example:25600", answer);
    let pending = a.coop_lookup.take().unwrap();
    a.coop_lookup = Some(PendingJoin {
        args: pending.args,
        lookup,
    });
    frames(&mut a, 30);
    assert!(a.coop.is_none() && a.coop_lookup.is_some() && a.coop_wait);
    open.send(()).unwrap();
    wait_for(&mut a, "the connection starts", |a| a.coop.is_some());
    assert!(a.coop_lookup.is_none() && a.coop_wait);
    assert!(a.coop.as_ref().is_some_and(|c| c.is_client()));
    assert!(
        a.coop_banner().unwrap().0.starts_with("Connecting to"),
        "now the connection's own wait"
    );
}

/// T08-145: Cancel (a tap, no key) while the name is looked up: back on the Join form, address kept, no complaint, and the late
/// answer starts nothing.
#[test]
fn cancelling_the_wait_returns_to_the_join_form_with_the_address() {
    let mut a = app();
    open_menu(&mut a);
    a.coop_start(&request(false, "friend.example:26000", 0));
    let (lookup, open) = held_lookup("friend.example:26000", Ok(Vec::new()));
    let pending = a.coop_lookup.take().unwrap();
    a.coop_lookup = Some(PendingJoin {
        args: pending.args,
        lookup,
    });
    frames(&mut a, 3);
    // A tap beside the button does nothing.
    a.take_input(UiInput::PointerReleased(ss2_ui::Vec2 { x: 5.0, y: 5.0 }));
    frames(&mut a, 1);
    assert!(a.coop_wait);
    let r = crate::coop_app::cancel_rect();
    a.take_input(UiInput::PointerReleased(ss2_ui::Vec2 {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    }));
    frames(&mut a, 2);
    assert!(!a.coop_wait && a.coop_lookup.is_none() && a.coop.is_none());
    assert_eq!(a.state.scene, Scene::Menu);
    assert!(a.coop_screen.is_some(), "the Join form");
    assert!(
        notice(&a).is_none(),
        "the player's own choice needs no message"
    );
    assert_eq!(
        a.coop_ux.prefs.address.as_deref(),
        Some("friend.example:26000")
    );
    // The lookup answers late: nothing starts.
    open.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    frames(&mut a, 3);
    assert!(a.coop.is_none() && !a.coop_wait);
}

/// T08-145: Escape or Back does the same.
#[test]
fn escape_cancels_the_wait_for_a_name_too() {
    use ss2_platform_api::{InputEvent, KeyCode, PlatformEvent};
    let mut a = app();
    open_menu(&mut a);
    a.coop_start(&request(false, "friend.example", 0));
    let (lookup, _open) = held_lookup("friend.example:25600", Ok(Vec::new()));
    let pending = a.coop_lookup.take().unwrap();
    a.coop_lookup = Some(PendingJoin {
        args: pending.args,
        lookup,
    });
    a.event(PlatformEvent::Input(InputEvent::Key {
        key: KeyCode::Escape,
        pressed: true,
        repeat: false,
    }));
    frames(&mut a, 2);
    assert!(a.coop_screen.is_some() && a.coop_lookup.is_none() && !a.coop_wait);
}

/// T08-145: a name nobody knows: the Join form again, and the sentence says which name.
#[test]
fn a_name_that_is_not_found_goes_back_to_the_form_with_a_sentence() {
    let mut a = app();
    open_menu(&mut a);
    a.coop_start(&request(false, "friend.example", 0));
    let (lookup, open) = held_lookup(
        "friend.example:25600",
        Err(std::io::Error::other("no such host")),
    );
    let pending = a.coop_lookup.take().unwrap();
    a.coop_lookup = Some(PendingJoin {
        args: pending.args,
        lookup,
    });
    open.send(()).unwrap();
    wait_for(&mut a, "the form comes back", |a| a.coop_screen.is_some());
    assert_eq!(
        notice(&a).as_deref(),
        Some("Cannot find friend.example. Check the address.")
    );
    assert!(a.coop.is_none() && !a.coop_wait);
    assert!(a.failure.is_none());
}

/// An address with a number in it is not looked up: the connection starts at once, as before.
#[test]
fn a_numbered_address_connects_without_a_lookup() {
    let mut a = app();
    open_menu(&mut a);
    a.coop_start(&request(false, "127.0.0.1:9", 0));
    assert!(a.coop_lookup.is_none());
    assert!(a.coop.as_ref().is_some_and(|c| c.is_client()));
    assert!(a.coop_wait);
}

/// T08-145: the lockout after too many guesses is not "wrong password": no new password is asked for, the wait is told.
#[test]
fn the_lockout_is_not_taken_for_a_wrong_password() {
    let refused = |reason: &str| ss2_ui::coop_addr::refused_text(reason, "10.0.0.5:25600");
    let mut a = app();
    open_menu(&mut a);
    a.reopen_coop_join(&refused(
        "too many wrong passwords: try again in 30 seconds",
    ));
    assert_eq!(
        notice(&a).as_deref(),
        Some("Too many wrong passwords. Try again in 30 seconds.")
    );
    assert!(!a.coop_typing());
    // The plain wrong password still asks again.
    a.reopen_coop_join(&refused("wrong password"));
    assert!(a.coop_typing(), "asks for the password");
}

/// T08-145: what shows over the pause menu: the state of the connection of a joined game (the phone opens that menu by itself when it
/// loses the focus, and the banner was drawn only while the scene was the game's).
#[test]
fn the_state_of_a_joined_game_is_said_over_its_pause_menu() {
    let mut a = app();
    assert_eq!(a.menu_banner(), None);
    a.start_level = Some(TEST_ROOM_ID.to_owned());
    until_playing(&mut a);
    a.pause();
    assert_eq!(a.state.scene, Scene::Menu);
    assert_eq!(a.menu_banner(), None, "a game of one has nothing to say");
    let args = |role| CoopArgs {
        role,
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    let host = crate::coop_app::CoopApp::start(&args(CoopRole::Host { port: 0 }), "").unwrap();
    a.coop = Some(host);
    assert_eq!(
        a.menu_banner(),
        None,
        "a host's own banner stays off the menu"
    );
    let client = args(CoopRole::Client {
        addr: "127.0.0.1:9".into(),
    });
    a.coop = Some(crate::coop_app::CoopApp::start(&client, "").unwrap());
    assert_eq!(
        a.menu_banner().as_deref(),
        Some("Connecting to 127.0.0.1:9...")
    );
}

/// T08-145, end to end: a host opened at the menu, and a guest who types a NAME (`localhost`, resolved on a thread, IPv4 first)
/// are both seated, on the real sockets of this machine.
#[test]
fn a_guest_who_types_a_name_joins_the_host_opened_at_the_menu() {
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut host = app();
    open_menu(&mut host);
    host.coop_start(&request(true, "", port));
    until_playing(&mut host);
    let mut guest = app();
    open_menu(&mut guest);
    guest.coop_start(&request(false, &format!("localhost:{port}"), 0));
    assert!(guest.coop_lookup.is_some() || guest.coop.is_some());
    let seated = |a: &App| match &a.phase {
        Some(Phase::Playing(p)) => p.session.seated().len() == 2,
        _ => false,
    };
    let until = Instant::now() + Duration::from_secs(40);
    while !(seated(&host) && seated(&guest)) {
        assert!(Instant::now() < until, "never seated");
        frames(&mut host, 1);
        frames(&mut guest, 1);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(guest.coop.as_ref().is_some_and(|c| c.is_client()));
}

/// T10-225: the character of a mod that is off is still the player's when the mod is on again, and another one chosen is that one.
#[test]
fn a_character_that_is_not_there_now_stays_chosen() {
    let mut a = app();
    let ux = &mut a.coop_ux;
    ux.looks = vec![String::new(), "netricsa".to_owned()];
    for (mine, index, then) in [
        (Some("of_a_mod"), 0, Some("of_a_mod")),
        (Some("of_a_mod"), 1, Some("netricsa")),
        (Some("netricsa"), 0, None),
        (None, 1, Some("netricsa")),
        (Some("netricsa"), 7, Some("netricsa")),
    ] {
        ux.prefs.character = mine.map(str::to_owned);
        ux.keep_character(index);
        assert_eq!(ux.prefs.character.as_deref(), then, "{mine:?} at {index}");
    }
    // Joining a game goes the same way.
    a.coop_ux.prefs.character = Some("of_a_mod".to_owned());
    a.coop_start(&request(false, "friend.example", 0));
    assert_eq!(a.coop_ux.prefs.character.as_deref(), Some("of_a_mod"));
}
