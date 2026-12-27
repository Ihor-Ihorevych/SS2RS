//! The host and the client loops on two real `PlaySession`s of a small synthetic world (no game data), over the loopback.

use std::sync::Arc;

use ss2_core::math::Vec2;
use ss2_game::coop::PlayerSlot;
use ss2_game::play::{PlayInput, PlaySession};
use ss2_sim::{Record, RecordValue, Transform};
use ss2_transport::{HostConfig, HostEndpoint, LoopbackNet};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::coop_net::{
    AppClock, MOD_HASH, NetHostLink, client_frame, client_over, handshake, host_frame,
};
use crate::coop_runtime::{ConnState, HostRuntime, net_from_play};

fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

fn puppet(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

#[test]
fn a_client_session_ends_up_with_the_hosts_puppets_and_a_second_player() {
    let records = [
        puppet(1, [3.0, 0.0, -4.0]),
        puppet(2, [-2.5, 0.0, -6.25]),
        puppet(3, [1.0, 0.0, -9.0]),
    ];
    let (mut host, mut replica) = (session(), session());
    host.gameplay_mut().spawn_records(&records);
    replica.gameplay_mut().spawn_records(&records);

    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut cfg = HostConfig::new(handshake());
    cfg.mod_hash = MOD_HASH;
    let mut hrt = HostRuntime::new(NetHostLink::new(HostEndpoint::new(ht, cfg)));
    let mut crt = client_over(ct, server, "Ann", 0);

    // The frames run on the clock of the real time; the loopback needs only that time passes, so the frames are paced.
    let clock = AppClock::new();
    let dt = 1.0 / 60.0;
    for frame in 0..120 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        let look = Vec2::new(if frame < 10 { 4.0 } else { 0.0 }, 0.0);
        let input = PlayInput {
            look,
            ..PlayInput::default()
        };
        let (yaw, pitch) = host.turn_view(input.look);
        host_frame(
            &mut hrt,
            &clock,
            &mut host,
            &net_from_play(&input, yaw, pitch, 0, 0, 0),
            dt,
        );
        let (yaw, pitch) = replica.turn_view(input.look);
        client_frame(
            &mut crt,
            &clock,
            &mut replica,
            &net_from_play(&input, yaw, pitch, 0, 0, 0),
            dt,
        );
    }

    assert_eq!(*crt.state(), ConnState::Connected(PlayerSlot(1)));
    assert_eq!(host.seat_count(), 2, "the client has a seat on the host");
    assert_eq!(host.player_name(PlayerSlot(1)), Some("Ann"));
    assert_eq!(replica.gameplay().alive_puppets().count(), 3);
    for p in host.gameplay().alive_puppets() {
        assert!(replica.gameplay().puppet(p.entity).is_some());
    }
}

#[test]
fn a_banner_covers_the_screen_or_a_strip() {
    let mut list = ss2_ui::DrawList::default();
    super::draw_banner(&mut list, "Connecting...", true);
    assert_eq!(list.quads.len(), 1);
    assert_eq!(list.texts[0].text, "Connecting...");
    assert!(list.quads[0].rect.h >= ss2_ui::CANVAS_H);
    let mut strip = ss2_ui::DrawList::default();
    super::draw_banner(&mut strip, "x", false);
    assert!(strip.quads[0].rect.h < ss2_ui::CANVAS_H);
}

/// T10-185: the renderer draws two rows of a line at most, about 52 of the big letters or 74 of the small ones each, and
/// the second row of a line lies over the line below it.
#[test]
fn a_long_reason_stands_in_the_banner_whole() {
    let rows = |text: &str| {
        let mut list = ss2_ui::DrawList::default();
        super::draw_banner(&mut list, text, true);
        list.texts
    };
    let mods = ["Renovation".to_owned(), "Extra".to_owned()];
    let sentence = ss2_ui::coop_addr::mods_differ_text(&mods);
    let drawn = rows(&sentence);
    assert!(
        drawn.iter().all(|r| r.text.chars().count() <= 74),
        "{drawn:?}"
    );
    let whole: Vec<&str> = drawn.iter().map(|r| r.text.as_ref()).collect();
    assert_eq!(whole.join(" "), sentence, "no word is lost");
    assert!(drawn.windows(2).all(|p| p[1].pos.y >= p[0].pos.y + 40.0));
    // A short reason is as it was, and the lines of a list keep their spaces.
    assert_eq!(rows("Lost the host").len(), 1);
    let list = rows("Waiting for players\n\n10.0.0.1:25600   10.0.0.2:25600");
    assert_eq!(list.len(), 3);
    assert_eq!(list[2].text, "10.0.0.1:25600   10.0.0.2:25600");
}

// ---------------------------------------------------------------------------------------------------------------
// T08-058: `CoopApp` over real UDP sockets on 127.0.0.1, with the follow logic the app runs around it.
// ---------------------------------------------------------------------------------------------------------------

use std::time::{Duration, Instant};

use super::{CoopApp, Live};
use crate::coop_runtime::{CoopArgs, CoopRole};

use ss2_game::play::coop_debug::first_difference;

const DT: f32 = 1.0 / 60.0;

fn host_app(level: &str) -> CoopApp {
    host_app_on(0, level)
}

fn host_app_on(port: u16, level: &str) -> CoopApp {
    let args = CoopArgs {
        role: CoopRole::Host { port },
        name: "Host".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    CoopApp::start(&args, level).unwrap()
}

/// A host on a port that UDP and TCP both have free, so that a tunnel program can reach him.
///
/// The host takes the TCP port of its UDP port's number, which another program may hold: then it plays without. The system says which
/// TCP port is free: UDP ports it picks itself can all lie in a range closed to TCP. It hands them out one after another and Windows
/// closes UDP ranges of 100 to 200 ports, so the tries pass over two such.
fn host_app_with_tunnel(level: &str) -> CoopApp {
    (0..500)
        .filter_map(|_| {
            std::net::TcpListener::bind("127.0.0.1:0")
                .ok()?
                .local_addr()
                .ok()
        })
        .filter(|at| std::net::UdpSocket::bind(at).is_ok())
        .map(|at| host_app_on(at.port(), level))
        .find(takes_tunnels)
        .expect("a port that is free for UDP and TCP")
}

fn host_port(app: &CoopApp) -> u16 {
    let Live::Host { rt, .. } = &app.live else {
        panic!("not a host")
    };
    match rt.link().endpoint().transport() {
        crate::coop_impair::AppTransport::Plain(t) => t.local_addr().unwrap().port(),
        crate::coop_impair::AppTransport::Impaired(_) => panic!("impaired"),
        crate::coop_impair::AppTransport::Test(_) => panic!("a test's own link"),
    }
}

/// Whether a tunnel program can reach this host over TCP.
fn takes_tunnels(app: &CoopApp) -> bool {
    let Live::Host { rt, .. } = &app.live else {
        return false;
    };
    matches!(
        rt.link().endpoint().transport(),
        crate::coop_impair::AppTransport::Plain(ss2_transport::Socket::Host(..))
    )
}

fn client_app(port: u16) -> CoopApp {
    let args = CoopArgs {
        role: CoopRole::Client {
            addr: format!("127.0.0.1:{port}"),
        },
        name: "Ann".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    CoopApp::start(&args, "").unwrap()
}

/// T08-086: a player who comes in through the TCP port (as a tunnel program connects) gets a seat like one on UDP.
#[test]
fn a_client_joins_through_a_tcp_tunnel_address() {
    let mut app = host_app_with_tunnel("room");
    let mut game = session();
    app.level_started(&mut game, "room");
    let mut client = ClientSide::new(host_port(&app), Duration::ZERO);
    let args = CoopArgs {
        role: CoopRole::Client {
            addr: format!("tcp://127.0.0.1:{}", host_port(&app)),
        },
        name: "Phone".into(),
        dedicated: false,
        max_players: None,
        password: String::new(),
    };
    client.app = Some(CoopApp::start(&args, "").unwrap());
    let mut host = Some((app, game));
    assert!(run_until(&mut host, &mut client, 20, |h, c| {
        c.session.is_some()
            && h.as_ref()
                .is_some_and(|(_, s)| s.player_name(PlayerSlot(1)) == Some("Phone"))
    }));
    assert_eq!(client.loaded, ["room"]);
}

/// T08-004: the only player of a server gets its world, and sees nobody else in it.
#[test]
fn a_client_joins_a_server_nobody_plays_on() {
    let args = CoopArgs {
        role: CoopRole::Host { port: 0 },
        name: "Server".into(),
        dedicated: true,
        max_players: None,
        password: String::new(),
    };
    let mut app = CoopApp::start(&args, "room").unwrap();
    let mut game = session();
    app.level_started(&mut game, "room");
    assert_eq!(game.seat_count(), 0);
    let mut client = ClientSide::new(host_port(&app), Duration::ZERO);
    let mut host = Some((app, game));
    assert!(run_until(&mut host, &mut client, 20, |_, c| {
        c.session
            .as_ref()
            .is_some_and(|s| s.replica_players().len() == 1)
    }));
    let seen = client.session.as_ref().unwrap();
    assert_eq!(seen.replica_players()[0].slot, PlayerSlot(1));
    assert_eq!(seen.local_player(), PlayerSlot(1));
}

/// T08-114: a host who stops and hosts again in the same run gets his port again, on UDP and on TCP.
#[test]
fn the_port_of_a_hosted_game_is_free_as_soon_as_the_game_is_over() {
    // The first host has to have the TCP port as well, or the second cannot get it back. Between the two another test of this run may
    // be handed the port by the system, so one lost try says nothing: a port that stays taken loses them all.
    let again = (0..5).any(|_| {
        let first = host_app_with_tunnel("room");
        let port = host_port(&first);
        drop(first);
        let again = host_app_on(port, "room");
        assert_eq!(host_port(&again), port);
        takes_tunnels(&again)
    });
    assert!(again, "the TCP port stays taken after the game is over");
}

/// T09-009: each machine learns who the other looks like, and still knows after a change of level.
#[test]
fn the_characters_of_both_players_are_known_on_both_machines() {
    let mut app = host_app("room");
    app.set_look(Some("BillieBob"));
    let mut game = session();
    app.level_started(&mut game, "room");
    let mut client = ClientSide::new(host_port(&app), Duration::ZERO);
    client.app.as_mut().unwrap().set_look(Some("yollanda"));
    let mut host = Some((app, game));
    let known = |s: &PlaySession| {
        s.player_look(PlayerSlot::HOST) == "billiebob" && s.player_look(PlayerSlot(1)) == "yollanda"
    };
    let both = |h: &Option<(CoopApp, PlaySession)>, c: &ClientSide| {
        h.as_ref().is_some_and(|(_, s)| known(s)) && c.session.as_ref().is_some_and(known)
    };
    assert!(run_until(&mut host, &mut client, 20, |h, c| both(h, c)));
    let (mut app, _) = host.take().unwrap();
    let mut next = session();
    app.level_started(&mut next, "hall");
    let mut host = Some((app, next));
    assert!(run_until(&mut host, &mut client, 20, |h, c| {
        c.loaded.last().is_some_and(|l| l == "hall") && both(h, c)
    }));
}

/// T09-783: the characters are changed while the game runs (what `App::wear_chosen_character` does on each side): the host
/// puts his into his own seat, the guest keeps his for the ask, and both machines end up knowing both changes, with no
/// message but those that already told them at joining.
#[test]
fn a_character_chosen_in_the_running_game_reaches_the_other_machine() {
    let mut app = host_app("room");
    app.set_look(Some("billiebob"));
    let mut game = session();
    app.level_started(&mut game, "room");
    let mut client = ClientSide::new(host_port(&app), Duration::ZERO);
    client.app.as_mut().unwrap().set_look(Some("yollanda"));
    let mut host = Some((app, game));
    let looks = |s: &PlaySession, h: &str, c: &str| {
        s.player_look(PlayerSlot::HOST) == h && s.player_look(PlayerSlot(1)) == c
    };
    let both = |h: &Option<(CoopApp, PlaySession)>, c: &ClientSide, hl: &str, cl: &str| {
        h.as_ref().is_some_and(|(_, s)| looks(s, hl, cl))
            && c.session.as_ref().is_some_and(|s| looks(s, hl, cl))
    };
    assert!(run_until(&mut host, &mut client, 20, |h, c| both(
        h,
        c,
        "billiebob",
        "yollanda"
    )));
    // The page of characters is left with other choices: the host's own seat changes at once, the guest's choice is asked.
    {
        let (app, game) = host.as_mut().unwrap();
        app.set_look(Some("zed"));
        game.set_player_look(PlayerSlot::HOST, "zed");
    }
    client.app.as_mut().unwrap().set_look(Some("amy"));
    assert!(run_until(&mut host, &mut client, 20, |h, c| both(
        h, c, "zed", "amy"
    )));
}

/// What `App` does around a client's `CoopApp`: waits without a level, loads the level it is told (taking `load` of
/// real time), builds the session, and plays.
struct ClientSide {
    app: Option<CoopApp>,
    session: Option<PlaySession>,
    /// (level, ready at)
    loading: Option<(String, Instant)>,
    load: Duration,
    /// The levels it was told to load, in order.
    loaded: Vec<String>,
}

impl ClientSide {
    fn new(port: u16, load: Duration) -> Self {
        Self {
            app: Some(client_app(port)),
            session: None,
            loading: None,
            load,
            loaded: Vec::new(),
        }
    }

    fn app(&self) -> &CoopApp {
        self.app.as_ref().unwrap()
    }

    fn step(&mut self) {
        let Some(app) = &mut self.app else { return };
        if let Some((level, ready)) = &self.loading {
            app.idle();
            if Instant::now() >= *ready {
                let level = level.clone();
                let mut s = session();
                app.level_started(&mut s, &level);
                self.session = Some(s);
                self.loading = None;
            }
            return;
        }
        let follow = match &mut self.session {
            None => {
                app.idle();
                app.level_to_follow()
            }
            Some(s) => {
                app.frame(s, &PlayInput::default(), DT);
                app.level_to_follow()
            }
        };
        if let Some(level) = follow {
            self.loaded.push(level.clone());
            self.loading = Some((level, Instant::now() + self.load));
        }
    }
}

fn pace() {
    std::thread::sleep(Duration::from_millis(4));
}

/// Runs both sides until `done` or `secs` of real time.
fn run_until(
    host: &mut Option<(CoopApp, PlaySession)>,
    client: &mut ClientSide,
    secs: u64,
    done: impl Fn(&Option<(CoopApp, PlaySession)>, &ClientSide) -> bool,
) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if done(host, client) {
            return true;
        }
        if let Some((app, s)) = host {
            app.frame(s, &PlayInput::default(), DT);
        }
        client.step();
        pace();
    }
    done(host, client)
}

fn in_sync(host: &Option<(CoopApp, PlaySession)>, client: &ClientSide) -> bool {
    match (host, &client.session) {
        (Some((_, h)), Some(c)) if c.is_replica() => first_difference(h, c).is_none(),
        _ => false,
    }
}

/// (e) `--connect` without `--level` and the menu's Join: the client connects first, says it is waiting, and loads the
/// level the host names; (c) the host is still on its loading screen when the client arrives.
#[test]
fn a_client_without_a_level_waits_for_a_host_that_is_still_loading() {
    let mut host_app0 = host_app("");
    let port = host_port(&host_app0);
    let mut client = ClientSide::new(port, Duration::from_millis(50));
    // The host is loading (idle only) for two seconds while the client connects.
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        host_app0.idle();
        client.step();
        pace();
    }
    assert!(client.app().ended().is_none());
    // Connected, and says so on the screen while it waits for a level to load.
    assert_eq!(client.app().client_slot(), Some(PlayerSlot(1)));
    assert!(
        client
            .app()
            .banner()
            .unwrap()
            .0
            .contains("Waiting for the host")
    );
    assert!(client.session.is_none() && client.loaded.is_empty());
    // The host's game is built: the level is announced.
    let mut hs = session();
    host_app0.level_started(&mut hs, "1_1_jungle");
    let mut host = Some((host_app0, hs));
    let ok = run_until(&mut host, &mut client, 20, |_, c| {
        c.session.as_ref().is_some_and(PlaySession::is_replica)
    });
    assert!(ok, "the client never got into the host's level");
    assert_eq!(client.loaded, ["1_1_jungle"]);
    assert_eq!(client.app().client_slot(), Some(PlayerSlot(1)));
    assert!(run_until(&mut host, &mut client, 10, in_sync));
}

/// (d) and (f) and (c): the client's load is slow and the host changes level twice and restarts while it loads; the
/// client ends in the host's newest level, is never dropped, and agrees with the host.
#[test]
fn a_slow_client_follows_a_host_that_changes_level_and_restarts() {
    let host_app0 = host_app("1_1_jungle");
    let port = host_port(&host_app0);
    let mut hs = session();
    let mut host_app0 = host_app0;
    host_app0.level_started(&mut hs, "1_1_jungle");
    let mut host = Some((host_app0, hs));
    // The first level is named by the player: no reload.
    let mut client = ClientSide::new(port, Duration::from_millis(1500));
    assert!(run_until(&mut host, &mut client, 20, |_, c| c.loaded.len() == 1));
    assert!(run_until(&mut host, &mut client, 20, in_sync));

    // The host moves on, and again right away; the client needs 1.5 s for each load it starts.
    for level in ["1_2_ApproachingVillage", "1_3_next"] {
        let (app, s) = host.as_mut().unwrap();
        *s = session();
        app.level_started(s, level);
        run_until(&mut host, &mut client, 1, |_, _| false);
    }
    assert!(run_until(&mut host, &mut client, 30, |_, c| c
        .loading
        .is_none()
        && c.loaded.last().map(String::as_str) == Some("1_3_next")
        && c.session.as_ref().is_some_and(PlaySession::is_replica)));
    assert!(run_until(&mut host, &mut client, 20, in_sync));
    assert!(client.app().ended().is_none());
    assert_eq!(client.app().client_slot(), Some(PlayerSlot(1)));

    // A restart of the same level (the team died).
    let before = client.loaded.len();
    let (app, s) = host.as_mut().unwrap();
    *s = session();
    app.level_started(s, "1_3_next");
    assert!(run_until(&mut host, &mut client, 30, |_, c| c.loaded.len()
        == before + 1
        && c.loading.is_none()
        && c.session.as_ref().is_some_and(PlaySession::is_replica)));
    assert!(run_until(&mut host, &mut client, 20, in_sync));
    assert_eq!(client.loaded.last().unwrap(), "1_3_next");
}

/// T08-113: a host who loads (a restart, a saved game, the list of levels) sends no world but answers: nothing is wrong
/// with the connection, and the player is not told so. One who is gone is another thing.
#[test]
fn a_host_who_loads_is_waited_for_and_one_who_is_gone_is_not() {
    let mut host_app0 = host_app("1_1_jungle");
    let port = host_port(&host_app0);
    let mut hs = session();
    host_app0.level_started(&mut hs, "1_1_jungle");
    let mut host = Some((host_app0, hs));
    let mut client = ClientSide::new(port, Duration::from_millis(10));
    assert!(run_until(&mut host, &mut client, 20, in_sync));
    assert_eq!(client.app().banner(), None);
    let mut busy = |client: &mut ClientSide, answers: bool| {
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end {
            if answers {
                host.as_mut().unwrap().0.idle();
            }
            client.step();
            pace();
        }
        client.app().banner().unwrap().0
    };
    assert_eq!(busy(&mut client, true), "Waiting for the host...");
    assert_eq!(busy(&mut client, false), "Reconnecting to the host...");
}

/// (g) The host quits to the menu: the client learns it at once (not after a timeout) and ends its run after the grace
/// time; the host's seat for it is freed when the client leaves.
#[test]
fn the_host_quitting_sends_the_client_back_to_its_menu() {
    let mut host_app0 = host_app("1_1_jungle");
    let port = host_port(&host_app0);
    let mut hs = session();
    host_app0.level_started(&mut hs, "1_1_jungle");
    let mut host = Some((host_app0, hs));
    let mut client = ClientSide::new(port, Duration::from_millis(10));
    assert!(run_until(&mut host, &mut client, 20, |_, c| c.loaded.len() == 1));
    assert!(run_until(&mut host, &mut client, 20, in_sync));

    drop(host.take()); // the host's `coop = None` on the way to the menu
    let started = Instant::now();
    let lost = run_until(&mut host, &mut client, 5, |_, c| {
        matches!(c.app().live_state(), ConnState::Lost(_))
    });
    assert!(lost, "the client was not told");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(matches!(client.app().live_state(), ConnState::Lost(r) if r.contains("host stopped")));
    // The screen says so, and after the grace time the app leaves.
    assert!(client.app().banner().unwrap().0.contains("host stopped"));
    for _ in 0..5 {
        client.step();
        let Some(app) = &mut client.app else { break };
        let s = client.session.as_mut().unwrap();
        app.frame(s, &PlayInput::default(), 1.0);
    }
    assert!(client.app().ended().is_some());
}

/// A client that quits tells the host, which frees the seat at once.
#[test]
fn a_client_that_quits_frees_its_seat_on_the_host() {
    let mut host_app0 = host_app("1_1_jungle");
    let port = host_port(&host_app0);
    let mut hs = session();
    host_app0.level_started(&mut hs, "1_1_jungle");
    let mut host = Some((host_app0, hs));
    let mut client = ClientSide::new(port, Duration::from_millis(10));
    assert!(run_until(&mut host, &mut client, 20, in_sync));
    assert_eq!(host.as_ref().unwrap().1.seat_count(), 2);
    client.app = None;
    let mut none = ClientSide {
        app: None,
        session: None,
        loading: None,
        load: Duration::ZERO,
        loaded: Vec::new(),
    };
    assert!(run_until(&mut host, &mut none, 5, |h, _| h
        .as_ref()
        .is_some_and(|(_, s)| s.seat_count() == 1)));
}

/// T08-072: an exit path that does not drop the app (the loop's exiting hook, a panic caught in `run`) calls
/// `leave()`: the client learns the host stopped within 2 s although the host's `CoopApp` is still alive.
#[test]
fn the_exit_hook_of_a_host_tells_the_client_without_dropping_the_app() {
    let mut host_app0 = host_app("1_1_jungle");
    let port = host_port(&host_app0);
    let mut hs = session();
    host_app0.level_started(&mut hs, "1_1_jungle");
    let mut host = Some((host_app0, hs));
    let mut client = ClientSide::new(port, Duration::from_millis(10));
    assert!(run_until(&mut host, &mut client, 20, in_sync));

    host.as_mut().unwrap().0.leave();
    host.as_mut().unwrap().0.leave(); // idempotent
    let kept = host.take(); // alive until the end of the test: no `Drop`
    let started = Instant::now();
    assert!(run_until(&mut host, &mut client, 5, |_, c| matches!(
        c.app().live_state(),
        ConnState::Lost(_)
    )));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(matches!(client.app().live_state(), ConnState::Lost(r) if r.contains("host stopped")));
    drop(kept);
}

/// T08-072: the same for a client: the exit hook frees its seat on the host at once, the app not dropped.
#[test]
fn the_exit_hook_of_a_client_frees_its_seat_without_dropping_the_app() {
    let mut host_app0 = host_app("1_1_jungle");
    let port = host_port(&host_app0);
    let mut hs = session();
    host_app0.level_started(&mut hs, "1_1_jungle");
    let mut host = Some((host_app0, hs));
    let mut client = ClientSide::new(port, Duration::from_millis(10));
    assert!(run_until(&mut host, &mut client, 20, in_sync));
    assert_eq!(host.as_ref().unwrap().1.seat_count(), 2);

    client.app.as_mut().unwrap().leave();
    client.app.as_mut().unwrap().leave();
    let kept = client.app.take();
    let started = Instant::now();
    let mut none = ClientSide {
        app: None,
        session: None,
        loading: None,
        load: Duration::ZERO,
        loaded: Vec::new(),
    };
    assert!(run_until(&mut host, &mut none, 5, |h, _| h
        .as_ref()
        .is_some_and(|(_, s)| s.seat_count() == 1)));
    assert!(started.elapsed() < Duration::from_secs(2));
    drop(kept);
}

/// T08-073: leaving to the main menu drops the host's `CoopApp` (`App::leave_game`): the client sees "host stopped" within 2 s.
#[test]
fn dropping_the_host_app_like_leave_to_menu_tells_the_client() {
    let mut host_app0 = host_app("1_1_jungle");
    let port = host_port(&host_app0);
    let mut hs = session();
    host_app0.level_started(&mut hs, "1_1_jungle");
    let mut host = Some((host_app0, hs));
    let mut client = ClientSide::new(port, Duration::from_millis(10));
    assert!(run_until(&mut host, &mut client, 20, in_sync));
    drop(host.take());
    let started = Instant::now();
    assert!(run_until(&mut host, &mut client, 5, |_, c| matches!(
        c.app().live_state(),
        ConnState::Lost(_)
    )));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(matches!(client.app().live_state(), ConnState::Lost(r) if r.contains("host stopped")));
}

/// T08-069: a screen over the game (Netricsa, a menu, the console) on either machine for longer than the host's idle
/// timeout (10 s): nobody is dropped, nobody has to rejoin (the run of 2026-12-20 did, after the client opened
/// Netricsa), the world goes on behind the screen and the snapshots keep arriving.
#[test]
fn a_modal_screen_for_longer_than_the_idle_timeout_drops_nobody() {
    let mut host_app0 = host_app("1_1_jungle");
    let port = host_port(&host_app0);
    let mut hs = session();
    host_app0.level_started(&mut hs, "1_1_jungle");
    let mut host = Some((host_app0, hs));
    let mut client = ClientSide::new(port, Duration::from_millis(10));
    assert!(run_until(&mut host, &mut client, 20, in_sync));
    assert_eq!(client.app().client_slot(), Some(PlayerSlot(1)));
    // The names are the players' own on both machines (and not "Player").
    assert_eq!(
        client.session.as_ref().unwrap().player_name(PlayerSlot(1)),
        Some("Ann")
    );
    assert!(run_until(&mut host, &mut client, 10, |h, c| {
        let (Some((_, hs)), Some(cs)) = (h, &c.session) else {
            return false;
        };
        hs.player_name(PlayerSlot::HOST) == Some("Host")
            && cs.player_name(PlayerSlot::HOST) == Some("Host")
            && hs.player_name(PlayerSlot(1)) == Some("Ann")
    }));

    let mut last_checks = client.session.as_ref().unwrap().prediction_stats().checks;
    let tick_before = host.as_ref().unwrap().1.stats().time;
    let started = Instant::now();
    let mut next_look = Instant::now() + Duration::from_secs(1);
    let mut frames = 0.0;
    while started.elapsed() < Duration::from_secs(12) {
        frames += 1.0;
        // The client has Netricsa open and the host a menu: both only run the modal frame.
        if let Some((app, s)) = &mut host {
            app.modal_frame(s, DT);
        }
        let Some(app) = &mut client.app else { break };
        let s = client.session.as_mut().unwrap();
        app.modal_frame(s, DT);
        assert!(app.ended().is_none());
        assert_eq!(app.client_slot(), Some(PlayerSlot(1)));
        if Instant::now() >= next_look {
            next_look += Duration::from_secs(1);
            // A reconnect resets the prediction's counters.
            let checks = s.prediction_stats().checks;
            assert!(
                checks >= last_checks,
                "the client reconnected: {checks} < {last_checks}"
            );
            last_checks = checks;
            assert_eq!(
                host.as_ref().unwrap().1.seat_count(),
                2,
                "the host dropped the client"
            );
            let Live::Host { rt, .. } = &host.as_ref().unwrap().0.live else {
                unreachable!()
            };
            assert_eq!(
                rt.link().endpoint().stats().held_seats,
                0,
                "the host gave the client up for silent"
            );
        }
        pace();
    }
    // Five seconds of the world, or half of the frames that a busy machine had the time for.
    let walked = host.as_ref().unwrap().1.stats().time - tick_before;
    assert!(
        walked > (frames * DT / 2.0).min(5.0),
        "the world stood still: {walked} s in {frames} frames"
    );
    // Back in the game: still in sync, still the same seat.
    assert!(run_until(&mut host, &mut client, 20, in_sync));
    assert_eq!(client.app().client_slot(), Some(PlayerSlot(1)));
    assert!(client.app().ended().is_none());
}
