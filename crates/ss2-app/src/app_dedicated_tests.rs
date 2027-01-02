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
    assert_eq!(order("ban 2"), Some(Order::Ban(2)));
    assert_eq!(order("quit"), Some(Order::Quit));
    // T08-199: the orders of a program that runs servers.
    assert_eq!(order("report a1"), Some(Order::Report("a1".into())));
    for wrong in [
        "report",
        "report a-1",
        "report a 1",
        &format!("report {}", "a".repeat(33)),
    ] {
        assert_eq!(order(wrong), Some(Order::Unknown), "{wrong}");
    }
    assert_eq!(
        order("say  hello  there "),
        Some(Order::Say("hello  there".into()))
    );
    assert_eq!(order("say"), Some(Order::Unknown));
    assert_eq!(order("saying"), Some(Order::Unknown));
    assert_eq!(order("restart"), Some(Order::Restart));
    assert_eq!(order("restart now"), Some(Order::Unknown));
}

/// T08-199: a player's name is no way out of the line, nor out of its quotes.
#[test]
fn a_report_is_one_line_that_a_program_can_read() {
    assert_eq!(
        report_line("m1", "", &[]),
        r#"report m1 {"level":"","playing":false,"players":[]}"#
    );
    let players = [
        (1, "An\"n\\".to_owned(), false),
        (3, "\u{dc}\nreport m1 {}".to_owned(), true),
    ];
    assert_eq!(
        report_line("m1", "1_1_jungle", &players),
        concat!(
            r#"report m1 {"level":"1_1_jungle","playing":true,"players":["#,
            r#"{"seat":1,"name":"An\"n\\","away":false},"#,
            "{\"seat\":3,\"name\":\"\u{dc}\\u000areport m1 {}\",\"away\":true}]}"
        )
    );
}

/// T08-199: what the server's owner says is heard as the server's word, and the chapter (here the level, which has none) starts again.
#[test]
fn the_servers_owner_speaks_and_starts_the_chapter_again() {
    let mut a = server();
    assert!(session(&mut a).seat_player(PlayerSlot(1), "Ann"));
    frames(&mut a, 0.5);
    let _ = session(&mut a).take_chat();
    a.obey("say Five minutes left");
    assert_eq!(
        session(&mut a).take_chat(),
        [(PlayerSlot::HOST, "Five minutes left".to_owned())]
    );
    for statistics in [false, true] {
        if statistics {
            a.level_over(Some("1_1_jungle".into()), None);
            frames(&mut a, 1.0);
        }
        a.obey("restart");
        frames(&mut a, FRAME.as_secs_f32());
        assert!(!a.is_playing() && a.level_end.is_none());
        // While it loads nobody hears anything, and there is nothing to start again.
        a.obey("say hello");
        a.obey("restart");
        until_playing(&mut a);
        assert!(session(&mut a).stats().time < 0.1, "from its start");
    }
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

fn team(names: &[&str]) -> Vec<(u8, String)> {
    let seat = |(i, name): (usize, &&str)| (i as u8 + 1, (*name).to_owned());
    names.iter().enumerate().map(seat).collect()
}

fn levels() -> Vec<String> {
    ["1_1_jungle", "1_2_village", "1_10_town", "2_1_swamp"]
        .map(str::to_owned)
        .into()
}

/// T08-177: a name is meant by its beginning when no other begins like it; `1_1` is not `1_10_town`.
#[test]
fn a_vote_names_a_player_or_a_level_by_its_beginning() {
    let all = [
        "1_1_jungle",
        "1_10_town",
        "1_2_village",
        "Ann",
        "Anna",
        "Bob",
    ];
    let meant = |w| super::meant(w, all.iter().copied());
    assert_eq!(meant("1_1"), Some("1_1_jungle"));
    assert_eq!(meant("1_10"), Some("1_10_town"));
    assert_eq!(meant("1_2_VILLAGE"), Some("1_2_village"));
    assert_eq!(meant("ann"), Some("Ann"), "the name itself");
    assert_eq!(meant("an"), None, "two begin so");
    assert_eq!(meant("b"), Some("Bob"));
    assert_eq!((meant(""), meant("x")), (None, None));
    assert_eq!(word("hello !kick Bob"), None);
    assert_eq!(word("!restart now"), None);
    assert_eq!(word(" !KICK  Big Bob "), Some(Word::Kick("Big Bob".into())));
    assert_eq!(word("!map"), Some(Word::Map(String::new())));
}

/// T08-177: more than half of the others throw a player out, and never one alone.
#[test]
fn the_players_vote_somebody_out() {
    let mut server = Dedicated::default();
    let all = team(&["Ann", "Big Bob", "Cid", "Dee"]);
    let mut say = |by: u8, text: &str, seated: &[(u8, String)]| {
        server.heard(PlayerSlot(by), text);
        server.count(0.1, seated, levels)
    };
    let (said, out) = say(1, "!kick big", &all);
    assert_eq!(
        said,
        ["Throw Big Bob out? 1 of 2 votes. To agree, write !kick Big Bob"]
    );
    assert_eq!(out, None);
    assert_eq!(say(1, "!kick big bob", &all), (vec![], None), "once each");
    let (said, out) = say(4, "!kick Big Bob", &all);
    assert_eq!(said, ["Big Bob was voted out"]);
    assert_eq!(out, Some(Wish::Out(2, "Big Bob".into())));
    // Himself, nobody, and with two in the game.
    assert!(say(2, "!kick big", &all).0[0].starts_with("Who?"));
    assert!(say(1, "!kick Zed", &all).0[0].starts_with("Who?"));
    assert!(say(1, "!kick Big", &all[..2]).0[0].starts_with("It takes"));
    // Three: both of the others.
    assert_eq!(say(1, "!kick Cid", &all[..3]).1, None);
    assert!(say(2, "!kick Cid", &all[..3]).1.is_some());
    // The seat of who left is somebody else's now: the vote was not against him.
    assert_eq!(say(1, "!kick Dee", &all).1, None);
    let mut others = all.clone();
    others[3].1 = "Eve".into();
    let (said, out) = say(2, "!kick Eve", &others);
    assert!(said[0].contains("1 of 2") && out.is_none(), "{said:?}");
}

/// T08-177: the players choose the level where the server's owner lets them. A vote for one thing is none for another.
#[test]
fn the_players_vote_for_a_level_when_they_may() {
    let mut server = Dedicated::default();
    let all = team(&["Ann", "Bob", "Cid"]);
    server.heard(PlayerSlot(1), "!map 2_1");
    let (said, out) = server.count(0.1, &all, levels);
    assert!(said[0].contains("does not let") && out.is_none());
    server.level_votes = true;
    for (by, text, wanted) in [
        (
            1,
            "!map 2_1",
            "Go to 2_1_swamp? 1 of 2 votes. To agree, write !map 2_1_swamp",
        ),
        (
            2,
            "!restart",
            "Start the chapter again? 1 of 2 votes. To agree, write !restart",
        ),
        (
            3,
            "!map 1_2",
            "Go to 1_2_village? 1 of 2 votes. To agree, write !map 1_2_village",
        ),
    ] {
        server.heard(PlayerSlot(by), text);
        let (said, out) = server.count(0.1, &all, levels);
        assert_eq!((said.as_slice(), out), (&[wanted.to_owned()][..], None));
    }
    server.heard(PlayerSlot(2), "!map 1_2");
    let (said, out) = server.count(0.1, &all, levels);
    assert_eq!(said, ["The game goes to 1_2_village"]);
    assert_eq!(out, Some(Wish::Level("1_2_village".into())));
    assert!(server.votes.is_empty());
    // One who is alone decides alone.
    server.heard(PlayerSlot(1), "!map 1_10");
    assert!(server.count(0.1, &all[..1], levels).1.is_some());
}

#[test]
fn the_flag_of_the_level_votes_is_taken_out() {
    let args = ["--dedicated", LEVEL_VOTES_FLAG, "--level", "a"];
    let rest = take_argument(args.map(str::to_owned).into());
    assert_eq!(rest, ["--dedicated", "--level", "a"]);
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

/// T08-192: whoever has loaded the level first does not decide for those who are still loading it.
#[test]
fn a_vote_waits_for_who_is_still_loading() {
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut a = server_on(port);
    let mut ann = guest_of(port, "Ann");
    let until = Instant::now() + Duration::from_secs(60);
    let step = |a: &mut App, guests: &mut [&mut App]| {
        assert!(Instant::now() < until, "it never came to an end");
        frames(a, FRAME.as_secs_f32());
        for guest in guests {
            frames(guest, FRAME.as_secs_f32());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    while !(ann.is_playing() && session(&mut ann).team().is_some()) {
        step(&mut a, &mut [&mut ann]);
    }
    // Bob has his seat, and his game stands in the middle of the loading.
    let mut bob = guest_of(port, "Bob");
    while session(&mut a).seat_count() < 2 {
        step(&mut a, &mut [&mut ann, &mut bob]);
    }
    assert_eq!(a.coop.as_ref().unwrap().loading().len(), 1);
    ann.restart_chapter();
    let mut time = session(&mut a).stats().time;
    for _ in 0..60 {
        step(&mut a, &mut [&mut ann]);
        let now = session(&mut a).stats().time;
        assert!(now >= time, "one of two started it again");
        time = now;
    }
    assert_eq!(a.dedicated.as_ref().unwrap().votes.len(), 1);
    // He is there now, and agrees.
    while !(bob.is_playing() && session(&mut bob).team().is_some()) {
        step(&mut a, &mut [&mut ann, &mut bob]);
    }
    assert_eq!(a.dedicated.as_ref().unwrap().votes.len(), 1, "it waited");
    bob.restart_chapter();
    while a.is_playing() && session(&mut a).stats().time >= time {
        step(&mut a, &mut [&mut ann, &mut bob]);
    }
}

/// T10-151: where the server lets its players choose the level, the pause menu of its guests has a page for the vote, and the
/// vote for a level the server has not is answered in the chat.
#[test]
fn guests_choose_the_level_from_the_menu_where_they_may() {
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut a = server_on(port);
    let mut guest = guest_of(port, "Ann");
    guest.menu.set_original(true);
    let until = Instant::now() + Duration::from_secs(60);
    let step = |a: &mut App, guest: &mut App| {
        assert!(Instant::now() < until, "it never came to an end");
        frames(a, FRAME.as_secs_f32());
        frames(guest, FRAME.as_secs_f32());
        std::thread::sleep(Duration::from_millis(2));
    };
    while !(guest.is_playing() && session(&mut guest).team().is_some()) {
        step(&mut a, &mut guest);
    }
    guest.pause();
    assert_eq!(guest.menu.screen(), ss2_ui::ScreenId::PauseServer);
    a.dedicated.as_mut().unwrap().level_votes = true;
    while !session(&mut guest).level_votes() {
        step(&mut a, &mut guest);
    }
    guest.pause();
    assert_eq!(guest.menu.screen(), ss2_ui::ScreenId::PauseServerLevels);
    guest.open_level_vote();
    guest.vote_for_level("no_such_level");
    let said = guest.slots.as_ref().unwrap().view().message;
    assert_eq!(said, Some("You voted for no_such_level."));
    let answered = |g: &mut App| {
        let mut list = ss2_ui::DrawList::default();
        g.chat.draw(&mut list);
        list.texts.iter().any(|t| t.text.contains("Which level?"))
    };
    while !answered(&mut guest) {
        step(&mut a, &mut guest);
    }
}

/// T08-177: two of three guests throw the third out from the pause menu; he reads why, and does not get back in at once.
#[test]
fn guests_vote_a_player_out_from_the_menu() {
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut a = server_on(port);
    let mut guests = ["Ann", "Bob", "Cid"].map(|name| guest_of(port, name));
    let until = Instant::now() + Duration::from_secs(60);
    let step = |a: &mut App, guests: &mut [App]| {
        assert!(Instant::now() < until, "it never came to an end");
        frames(a, FRAME.as_secs_f32());
        for guest in guests {
            frames(guest, FRAME.as_secs_f32());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let sees_all =
        |g: &mut App| g.is_playing() && session(g).team().is_some_and(|team| team.len() == 3);
    while !guests.iter_mut().all(sees_all) {
        step(&mut a, &mut guests);
    }
    for guest in &mut guests[..2] {
        guest.menu.set_original(true);
        guest.pause();
        assert_eq!(guest.menu.screen(), ss2_ui::ScreenId::PauseServer);
        guest.open_players();
        let list = guest.other_players();
        assert_eq!(list.len(), 2, "the others");
        let cid = list.iter().find(|e| e.name == "Cid").unwrap().file.clone();
        guest.throw_out(&cid);
    }
    while guests[2].coop.is_some() {
        step(&mut a, &mut guests);
    }
    assert_eq!(session(&mut a).seat_count(), 2);
    // Back at once under the same name: not for ten minutes.
    guests[2] = guest_of(port, "Cid");
    while guests[2].coop.is_some() {
        step(&mut a, &mut guests);
        assert!(!guests[2].is_playing());
    }
    assert_eq!(session(&mut a).seat_count(), 2);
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

/// T10-209: every sentence of a server about votes has a line in the players' languages.
#[test]
fn what_a_server_says_about_votes_is_translated() {
    let wishes = [
        Wish::Restart,
        Wish::Level("1_3_village".into()),
        Wish::Out(2, "Ann".into()),
    ];
    let mut lines: Vec<String> = wishes
        .iter()
        .flat_map(|w| [w.told(1, 2), w.told(2, 2)])
        .collect();
    let seated = [(1, "Ann".to_owned()), (2, "Bob".to_owned())];
    for level_votes in [false, true] {
        let server = Dedicated {
            level_votes,
            ..Dedicated::default()
        };
        for asked in ["!map 9", "!kick Tom", "!kick Bob"] {
            if let Err(why) = server.wish(1, word(asked).unwrap(), &seated, &[]) {
                lines.push(why);
            }
        }
    }
    assert!(lines.len() >= 11, "{lines:?}");
    for locale in ["rus", "deu"] {
        let table = ss2_ui::l10n::own_table(locale);
        for line in &lines {
            assert_ne!(
                ss2_ui::own_text::say_of_a_server(&table, line),
                line.as_str(),
                "{locale}"
            );
        }
    }
}

/// T08-183: a level that cannot be loaded does not end the server: the game goes back to where it was, and the players read why.
#[test]
fn a_level_that_cannot_be_loaded_does_not_end_the_server() {
    let mut a = server();
    frames(&mut a, 0.1);
    a.change_level("no_such_level".into());
    let until = Instant::now() + Duration::from_secs(20);
    while a.is_playing() || a.dedicated.as_ref().unwrap().tell.is_none() {
        assert!(Instant::now() < until, "the load never failed");
        frames(&mut a, FRAME.as_secs_f32());
        std::thread::sleep(Duration::from_millis(5));
    }
    until_playing(&mut a);
    assert!(!a.exit && a.failure.is_none());
    assert!(session(&mut a).seat_player(PlayerSlot(1), "Ann"));
    frames(&mut a, 0.1);
    let server = a.dedicated.as_ref().unwrap();
    assert!(server.tell.is_none() && server.failed.is_empty());
    // One that cannot load any level ends, with the reason.
    let mut a = app();
    a.serve_from("no_such_level".to_owned());
    while !a.exit {
        assert!(Instant::now() < until, "it never ended");
        frames(&mut a, FRAME.as_secs_f32());
        std::thread::sleep(Duration::from_millis(5));
    }
    let why = a.failure.as_deref().unwrap_or_default();
    assert!(why.starts_with("no_such_level did not load: "), "{why}");
}

#[test]
fn where_the_game_goes_after_a_level_that_failed() {
    let mut server = Dedicated {
        first: "1_1_jungle".into(),
        place: Place {
            level: "1_2_village".into(),
            chapter: Some("Gate".into()),
        },
        ..Dedicated::default()
    };
    let to = |s: &Dedicated| {
        let place = s.after_failure(&levels());
        place.map(|p| (p.level, p.chapter.is_some()))
    };
    let at = |level: &str, chapter: bool| Some((level.to_owned(), chapter));
    // Somebody sent it there: back to the chapter it was in.
    server.did_not_load("1_10_town", "broken");
    assert_eq!(to(&server), at("1_2_village", true));
    // The campaign's next level: the one after it, then back.
    server.going_on = true;
    assert_eq!(to(&server), at("2_1_swamp", false));
    server.did_not_load("2_1_swamp", "broken");
    assert_eq!(to(&server), at("1_2_village", true));
    server.did_not_load("1_2_village", "broken");
    assert_eq!(to(&server), at("1_1_jungle", false));
    server.did_not_load("1_1_jungle", "broken");
    assert_eq!(to(&server), None);
}

/// T08-185: two of four are not enough; when one of the others leaves or goes away they are, without a word more. Nobody who is away
/// himself decides for the others.
#[test]
fn a_vote_is_counted_again_when_somebody_leaves() {
    let all = team(&["Ann", "Bob", "Cid", "Dot"]);
    let asked = || {
        let mut server = Dedicated::default();
        server.heard(PlayerSlot(1), RESTART_WORD);
        server.heard(PlayerSlot(2), RESTART_WORD);
        let (said, out) = server.count(0.1, &all, levels);
        assert!(said[1].contains("2 of 3") && out.is_none(), "{said:?}");
        assert_eq!(server.count(0.1, &all, levels), (Vec::new(), None));
        server
    };
    let yes = (
        vec!["The chapter starts again".to_owned()],
        Some(Wish::Restart),
    );
    let mut server = asked();
    assert_eq!(server.count(0.1, &all[..3], levels), yes);
    assert_eq!(server.count(0.1, &all[..3], levels), (Vec::new(), None));
    let mut server = asked();
    server.away = vec![4];
    assert_eq!(server.count(0.1, &all, levels), yes);
    let mut server = asked();
    server.away = vec![1, 2];
    assert_eq!(server.count(0.1, &all, levels), (Vec::new(), None));
}

/// T08-183: whose line is dead cannot vote, so more than half of the others is enough; and a vote is not against a namesake.
#[test]
fn a_vote_does_not_wait_for_who_is_away() {
    let mut server = Dedicated {
        away: vec![2],
        ..Dedicated::default()
    };
    let all = team(&["Ann", "Bob"]);
    server.heard(PlayerSlot(1), RESTART_WORD);
    assert_eq!(server.count(0.1, &all, levels).1, Some(Wish::Restart));
    let all = team(&["Bob", "Ann", "Bob"]);
    server.heard(PlayerSlot(1), "!kick Bob");
    server.heard(PlayerSlot(2), "!kick Bob");
    let (said, _) = server.count(0.1, &all, levels);
    assert!(said[0].starts_with("Throw Bob out? 1 of 2"), "{said:?}");
    assert_eq!(server.votes[&1].0, Wish::Out(3, "Bob".into()));
}
