use std::time::{Duration, Instant};

use super::super::tests::{app, until_playing};
use super::*;
use crate::coop_runtime::{CoopArgs, CoopRole};
use crate::play::TEST_ROOM_ID;
use ss2_game::coop::PlayerSlot;
use ss2_platform_api::PlatformEvent;

fn frames(a: &mut App, seconds: f32) {
    for index in 0..(seconds / FRAME.as_secs_f32()).ceil() as u64 {
        a.frame(&FrameInfo {
            index,
            delta: FRAME,
        });
    }
}

/// A server in the test room, on a port the system picks.
fn server() -> App {
    server_on(0)
}

fn server_on(port: u16) -> App {
    let mut a = app();
    a.coop_menu_args = Some(CoopArgs {
        role: CoopRole::Host { port },
        name: "Server".into(),
        dedicated: true,
        max_players: None,
        password: String::new(),
    });
    a.serve_from(TEST_ROOM_ID.to_owned());
    until_playing(&mut a);
    a
}

fn session(a: &mut App) -> &mut ss2_game::play::PlaySession {
    match &mut a.phase {
        Some(Phase::Playing(p)) => &mut p.session,
        _ => panic!("not playing"),
    }
}

#[test]
fn nobody_plays_on_a_server_and_its_world_waits_for_the_first_player() {
    let mut a = server();
    assert_eq!(session(&mut a).seat_count(), 0);
    frames(&mut a, 0.5);
    let before = session(&mut a).stats().time;
    frames(&mut a, 0.5);
    assert_eq!(session(&mut a).stats().time, before, "the world stands");
    assert!(session(&mut a).seat_player(PlayerSlot(1), "Ann"));
    frames(&mut a, 0.5);
    assert!(session(&mut a).stats().time > before + 0.3, "and goes on");
}

/// T08-133: a server nobody is on looks for a newcomer four times less often than it steps a game, and is at full speed from the
/// frame he is there in.
#[test]
fn an_empty_server_rests_until_somebody_comes() {
    let free = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut a = server_on(port);
    assert_eq!(a.server_frame(), RESTING_FRAME);
    let started = Instant::now();
    let mut guest =
        crate::coop_net::app_client(&format!("127.0.0.1:{port}"), "Ann", "", 0).unwrap();
    while a.server_frame() == RESTING_FRAME {
        assert!(started.elapsed() < Duration::from_secs(20), "he is let in");
        guest.idle(started.elapsed().as_micros() as u64);
        a.frame(&FrameInfo {
            index: 0,
            delta: RESTING_FRAME,
        });
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(a.server_frame(), FRAME);
    assert_eq!(session(&mut a).seat_count(), 1);
}

/// T08-132: what `--set` put into the settings is what the game on the server is played by.
#[test]
fn a_server_plays_by_the_rules_it_was_given() {
    let mut a = app();
    let rules = ["friendly_fire=on".to_owned(), "max_lives=9".to_owned()];
    a.game = crate::app::with_rules(std::mem::take(&mut a.game), &rules).unwrap();
    assert_eq!(a.game.changed_rules(), ["max_lives=9", "friendly_fire=on"]);
    a.serve_from(TEST_ROOM_ID.to_owned());
    until_playing(&mut a);
    let toggles = *session(&mut a).game_mode_mut().rules_mut().toggles();
    assert!(toggles.friendly_fire);
    assert_eq!(toggles.max_lives, 9);
}

#[test]
fn a_server_leaves_the_statistics_by_itself_and_starts_over_after_the_last_level() {
    let mut a = server();
    a.level_over(None, Some("END.ogv".into()));
    frames(&mut a, STATISTICS_SECONDS - 1.0);
    assert!(a.level_end.is_some(), "the players read them");
    frames(&mut a, 1.5);
    assert!(a.level_end.is_none());
    let until = Instant::now() + Duration::from_secs(20);
    while !a.is_playing() {
        assert!(Instant::now() < until, "the first level never came back");
        frames(&mut a, 0.05);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(a.coop.is_some(), "the players stay connected");
    assert_eq!(session(&mut a).seat_count(), 0);
}

/// T08-138: `map` takes the server to a level at any moment, also from the statistics of the one before.
#[test]
fn the_servers_owner_changes_the_level() {
    let mut a = server();
    frames(&mut a, 0.2);
    a.obey("map no_such_level");
    frames(&mut a, 0.1);
    assert!(a.is_playing(), "a wrong name changes nothing");
    for statistics in [false, true] {
        if statistics {
            a.level_over(Some("1_1_jungle".into()), None);
            frames(&mut a, 1.0);
            assert!(a.level_end.is_some());
        }
        a.obey(&format!("map {}", TEST_ROOM_ID.to_uppercase()));
        frames(&mut a, FRAME.as_secs_f32());
        assert!(!a.is_playing() && a.level_end.is_none());
        until_playing(&mut a);
        assert!(session(&mut a).stats().time < 0.1, "from its start");
        assert!(a.coop.is_some(), "the players stay connected");
        assert!(a.pending_carry.is_none());
    }
}

/// T08-140: a server writes down where its game is; one that is started after it goes on there.
#[test]
fn a_server_goes_on_where_the_one_before_was() {
    let folder = tempfile::tempdir().unwrap();
    let mut a = app();
    a.options_path = Some(folder.path().join("options.toml"));
    a.coop_menu_args = Some(CoopArgs {
        role: CoopRole::Host { port: 0 },
        name: "Server".into(),
        dedicated: true,
        max_players: None,
        password: String::new(),
    });
    let file = a.place_file().unwrap();
    assert_eq!(a.last_place(&file), None);
    a.serve_from(TEST_ROOM_ID.to_owned());
    until_playing(&mut a);
    frames(&mut a, 0.1);
    let here = |chapter: Option<&str>| Place {
        level: TEST_ROOM_ID.to_owned(),
        chapter: chapter.map(str::to_owned),
    };
    assert_eq!(a.last_place(&file), Some(here(None)));
    // The players get to a chapter, and all of it is there again.
    let server = a.dedicated.as_mut().unwrap();
    server.is_at(TEST_ROOM_ID, Some("Second_Chapter"));
    assert_eq!(a.last_place(&file), Some(here(Some("Second_Chapter"))));
    // A server that goes on there does not forget the chapter before somebody comes.
    a.go_on_at(here(Some("Second_Chapter")));
    assert_eq!(a.start_level.as_deref(), Some(TEST_ROOM_ID));
    assert_eq!(a.start_chapter.as_deref(), Some("Second_Chapter"));
    frames(&mut a, FRAME.as_secs_f32());
    assert!(!a.is_playing());
    until_playing(&mut a);
    frames(&mut a, 0.1);
    assert_eq!(a.last_place(&file), Some(here(Some("Second_Chapter"))));
    // Another level begins without one.
    let server = a.dedicated.as_mut().unwrap();
    server.is_at("1_2_ApproachingVillage", None);
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(Place::parse(&text).unwrap().level, "1_2_ApproachingVillage");
    assert_eq!(Place::parse(&text).unwrap().chapter, None);
    assert_eq!(a.last_place(&file), None, "no such level here");
    assert_eq!(Place::parse("nonsense"), None);
}

#[test]
fn a_team_out_of_lives_goes_on_by_itself() {
    let mut a = server();
    let s = session(&mut a);
    assert!(s.seat_player(PlayerSlot(1), "Ann"));
    s.as_seat(PlayerSlot(1), |s| {
        s.game_mode_mut().set_lives_state(0, true)
    });
    assert!(session(&mut a).game_over());
    frames(&mut a, GAME_OVER_SECONDS + 0.5);
    assert!(!session(&mut a).game_over());
    assert_eq!(session(&mut a).seat_count(), 1);
}

#[test]
fn the_console_knows_its_orders() {
    assert_eq!(order(""), None);
    assert_eq!(order(" status "), Some(Order::Status));
    assert_eq!(order("kick 2"), Some(Order::Kick(2)));
    assert_eq!(order("kick Ann"), Some(Order::Unknown));
    assert_eq!(order("kick"), Some(Order::Unknown));
    assert_eq!(order("map"), Some(Order::Map(None)));
    assert_eq!(
        order("map 1_2_ApproachingVillage"),
        Some(Order::Map(Some("1_2_ApproachingVillage".into())))
    );
    assert_eq!(order("quit"), Some(Order::Quit));
}

#[test]
fn a_server_without_the_games_files_says_so() {
    let mut a = app();
    assert!(a.make_dedicated(None).is_err_and(|e| e.contains("--data")));
}

/// T08-020b: what `systemctl stop` and `docker stop` send is a `quit`, not the process's end.
#[cfg(target_os = "linux")]
#[test]
fn a_service_manager_stops_the_server_as_quit_does() {
    let (say, said) = std::sync::mpsc::channel();
    super::quit_on_signal(say);
    let me = std::process::id().to_string();
    let sent = std::process::Command::new("kill")
        .args(["-TERM", &me])
        .status();
    assert!(sent.unwrap().success());
    let line = said.recv_timeout(std::time::Duration::from_secs(10));
    assert_eq!(line.as_deref(), Ok("quit"));
}

/// T08-162: a server whose port is taken ends and says why. It went on, deaf, and a service manager saw nothing wrong.
#[test]
fn a_server_that_cannot_listen_ends() {
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let a = server_on(taken.local_addr().unwrap().port());
    assert!(a.exit);
    let why = a.failure.as_deref().unwrap_or_default();
    assert!(why.contains("cannot listen"), "{why}");
    assert!(!server().exit);
}

/// T08-162: more than half of the players start a chapter again, by a word in the chat.
#[test]
fn the_players_of_a_server_vote_to_start_the_chapter_again() {
    let mut a = server();
    for (slot, name) in [(1, "Ann"), (2, "Bob"), (3, "Cid")] {
        assert!(session(&mut a).seat_player(PlayerSlot(slot), name));
    }
    frames(&mut a, 1.0);
    let begun_again = |a: &mut App| !a.is_playing() || session(a).stats().time < 0.5;
    session(&mut a).chat(PlayerSlot(1), "restart?");
    session(&mut a).chat(PlayerSlot(1), " !Restart ");
    session(&mut a).chat(PlayerSlot(1), RESTART_WORD);
    frames(&mut a, 0.2);
    assert!(!begun_again(&mut a), "one of three");
    // What was wished long ago does not count.
    frames(&mut a, VOTE_SECONDS);
    session(&mut a).chat(PlayerSlot(2), RESTART_WORD);
    frames(&mut a, 0.2);
    assert!(!begun_again(&mut a), "one of three");
    session(&mut a).chat(PlayerSlot(3), RESTART_WORD);
    frames(&mut a, 0.1);
    assert!(begun_again(&mut a), "two of three");
    until_playing(&mut a);
    assert!(!a.exit && a.dedicated.as_ref().unwrap().votes.is_empty());
}

/// T08-162: a full disk at one chapter does not make the server forget all that come after it.
#[test]
fn a_place_that_could_not_be_written_is_no_end_of_it() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("later").join("server.toml");
    let mut server = Dedicated {
        place_file: Some(file.clone()),
        ..Dedicated::default()
    };
    // A file where its folder has to be: the write fails.
    std::fs::write(file.parent().unwrap(), "").unwrap();
    server.is_at("a", Some("One"));
    std::fs::remove_file(file.parent().unwrap()).unwrap();
    server.is_at("a", Some("Two"));
    let place = Place::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(place.chapter.as_deref(), Some("Two"));
}

/// A game that joins the server at `port` from its menu.
fn guest_of(port: u16, name: &str) -> App {
    let mut guest = app();
    guest.coop_from_menu = true;
    guest.begin_coop_wait(&CoopArgs {
        role: CoopRole::Client {
            addr: format!("127.0.0.1:{port}"),
        },
        name: name.into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    });
    guest
}

/// T08-162: "Restart Chapter" of the menu is that word for a guest of a server.
#[test]
fn a_guests_menu_votes_on_a_server() {
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut a = server_on(port);
    let mut guest = guest_of(port, "Ann");
    let until = Instant::now() + Duration::from_secs(60);
    let mut asked = false;
    let mut before = 0.0;
    loop {
        assert!(
            Instant::now() < until,
            "never started again (asked: {asked})"
        );
        frames(&mut a, FRAME.as_secs_f32());
        frames(&mut guest, FRAME.as_secs_f32());
        std::thread::sleep(Duration::from_millis(2));
        if asked {
            if !a.is_playing() || session(&mut a).stats().time < before {
                break;
            }
        } else if guest.is_playing()
            && a.is_playing()
            && session(&mut a).stats().time > 1.0
            && session(&mut guest).team().is_some()
        {
            before = session(&mut a).stats().time;
            guest.restart_chapter();
            asked = true;
        }
    }
}

/// T08-171, the owner's report: while one player still saw a movie the other had skipped it and played. A server without a
/// screen waits for its players too: the level begins, and the statistics' time, when the movie is over for all of them.
#[test]
fn a_server_waits_until_its_players_have_left_the_movie_together() {
    use crate::coop_impair::AppTransport;
    use crate::coop_net::NetClientLink;
    use crate::coop_runtime::{ClientLink, ClientRuntime};
    use crate::coop_showing::{Notice, Part, What};
    type Guest = ClientRuntime<NetClientLink<AppTransport>>;
    let free = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut a = server_on(port);
    let started = Instant::now();
    let mut guests: Vec<Guest> = ["Ann", "Ben"]
        .map(|name| crate::coop_net::app_client(&format!("127.0.0.1:{port}"), name, "", 0).unwrap())
        .into();
    // Both sides for `seconds` of the server's time.
    let run = |a: &mut App, guests: &mut Vec<Guest>, seconds: f32| {
        for _ in 0..(seconds / FRAME.as_secs_f32()).ceil() as u32 {
            for guest in guests.iter_mut() {
                guest.idle(started.elapsed().as_micros() as u64);
            }
            a.frame(&FrameInfo {
                index: 0,
                delta: FRAME,
            });
            std::thread::sleep(Duration::from_millis(3));
        }
    };
    while session(&mut a).seat_count() < 2 {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "they are let in"
        );
        run(&mut a, &mut guests, 0.1);
    }
    run(&mut a, &mut guests, 0.5);
    let movie = Some("Intro.ogv".to_owned());
    for (what, reads) in [(What::Entry, false), (What::Outro, true)] {
        if reads {
            // (The test room names no movie, so the server is told of one.)
            a.level_over(None, None);
        }
        a.show_to_the_team(what, &[&movie]);
        run(&mut a, &mut guests, 0.5);
        let told = |guest: &Guest| Notice::of(guest.link().host_word().expect("he knows words"));
        let number = told(&guests[0]).number;
        assert_eq!(
            (told(&guests[1]).what, told(&guests[1]).over),
            (what, false)
        );
        let part = |skip| Part {
            number,
            skip,
            ..Part::default()
        };
        guests[0].link_mut().set_word(part(true).word());
        guests[1].link_mut().set_word(part(false).word());
        let before = session(&mut a).stats().time;
        run(
            &mut a,
            &mut guests,
            if reads { STATISTICS_SECONDS + 1.0 } else { 1.0 },
        );
        assert_eq!(session(&mut a).stats().time, before, "the world stands");
        assert_eq!(a.level_end.is_some(), reads, "and so do the statistics");
        for guest in &guests {
            let told = told(guest);
            assert_eq!((told.over, told.have, told.need), (false, 1, 2));
        }
        guests[1].link_mut().set_word(part(true).word());
        run(&mut a, &mut guests, 0.5);
        assert!(guests.iter().all(|g| told(g).over));
        if !reads {
            run(&mut a, &mut guests, 0.5);
            assert!(session(&mut a).stats().time > before + 0.3, "it goes on");
        }
    }
}

/// T08-171: the same with the players' own games: who is through with his movie waits with it on the screen, his key is a
/// vote, and all leave it together.
#[test]
fn two_players_leave_a_movie_together() {
    use crate::app::movies::MovieAfter;
    use crate::coop_showing::What;
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut all = [
        server_on(port),
        guest_of(port, "Ann"),
        guest_of(port, "Ben"),
    ];
    let run = |all: &mut [App; 3], seconds: f32| {
        for _ in 0..(seconds / FRAME.as_secs_f32()).ceil() as u32 {
            for a in all.iter_mut() {
                frames(a, FRAME.as_secs_f32());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let until = Instant::now() + Duration::from_secs(60);
    while !(all.iter().all(|a| a.is_playing()) && session(&mut all[0]).seat_count() == 2) {
        assert!(Instant::now() < until, "they never came");
        run(&mut all, 0.05);
    }
    run(&mut all, 1.0);
    let movie = Some("Intro.ogv".to_owned());
    all[0].show_to_the_team(What::Entry, &[&movie]);
    run(&mut all, 0.3);
    for guest in &mut all[1..] {
        guest.begin_movies(vec!["Intro.ogv".into()], MovieAfter::Resume);
    }
    // Ann has no such file: she is through with it at once. Ben sees a little more than a second and turns to another
    // window, for which his movie waits.
    all[2].movie = Some(crate::movie_screen::tests::silent_movie());
    run(&mut all, 1.05);
    all[2].window_focused = false;
    run(&mut all, 1.0);
    assert!(all[1].movie.is_some(), "Ann waits");
    let click = PlatformEvent::Input(ss2_platform_api::InputEvent::Key {
        key: ss2_platform_api::KeyCode::Space,
        pressed: true,
        repeat: false,
    });
    let before = session(&mut all[0]).stats().time;
    all[1].movie_event(&click);
    run(&mut all, 1.0);
    assert!(
        all[1].movie.is_some() && all[2].movie.is_some(),
        "one of two"
    );
    assert_eq!(session(&mut all[0]).stats().time, before);
    all[2].movie_event(&click);
    run(&mut all, 1.0);
    assert!(all.iter().all(|a| a.movie.is_none() && a.is_playing()));
    assert!(session(&mut all[0]).stats().time > before);

    // The next level: Ann, whose game has no movie for it, is there while Ben's still loads. She waits, and so does the level.
    all[0].show_to_the_team(What::Entry, &[&movie]);
    all[0].start_loading(TEST_ROOM_ID);
    let until = Instant::now() + Duration::from_secs(20);
    while all[1].movie.is_none() {
        assert!(Instant::now() < until, "Ann never waits");
        for a in &mut all[..2] {
            frames(a, FRAME.as_secs_f32());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..60 {
        for a in &mut all[..2] {
            frames(a, FRAME.as_secs_f32());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(all[1].movie.is_some());
    assert_eq!(session(&mut all[0]).stats().time, 0.0, "it has not begun");
    let until = Instant::now() + Duration::from_secs(20);
    while !(all.iter().all(|a| a.movie.is_none() && a.is_playing())
        && session(&mut all[0]).stats().time > 0.5)
    {
        assert!(Instant::now() < until, "it never begins");
        run(&mut all, 0.05);
    }
}
