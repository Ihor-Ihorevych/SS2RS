use super::*;

#[derive(Default)]
struct FakeHostLink {
    incoming: Vec<HostLinkEvent>,
    snapshots: Vec<(u8, u32, u32, Vec<u8>)>,
    events: Vec<Vec<u8>>,
    kicked: Vec<u8>,
    resets: u32,
    slot_resets: Vec<u8>,
    origins: std::collections::BTreeMap<u8, std::net::IpAddr>,
}

impl HostLink for FakeHostLink {
    fn poll(&mut self, _now_us: u64) -> Vec<HostLinkEvent> {
        std::mem::take(&mut self.incoming)
    }
    fn send_snapshot(&mut self, slot: u8, tick: u32, acked: u32, bytes: &[u8]) {
        self.snapshots.push((slot, tick, acked, bytes.to_vec()));
    }
    fn send_event(&mut self, bytes: &[u8]) {
        self.events.push(bytes.to_vec());
    }
    fn kick(&mut self, slot: u8, _reason: &str) {
        self.kicked.push(slot);
    }
    fn origin(&self, slot: u8) -> Option<std::net::IpAddr> {
        self.origins.get(&slot).copied()
    }
    fn flush(&mut self, _now_us: u64) {}
    fn reset_baselines(&mut self) {
        self.resets += 1;
    }
    fn reset_baseline(&mut self, slot: u8) {
        self.slot_resets.push(slot);
    }
}

#[derive(Default)]
struct FakeGame {
    seated: Vec<u8>,
    steps: Vec<Vec<(PlayerSlot, NetInput)>>,
    full: bool,
    pending_events: Vec<Vec<u8>>,
    names: Vec<String>,
    resynced: Vec<u8>,
    protected: Vec<u8>,
    let_go: Vec<u8>,
    away: bool,
    said: Vec<(u8, String)>,
}

impl CoopHost for FakeGame {
    fn add_player(&mut self, slot: PlayerSlot, name: &str) -> bool {
        if self.full {
            return false;
        }
        self.names.push(name.to_owned());
        self.seated.push(slot.0);
        true
    }
    fn remove_player(&mut self, slot: PlayerSlot) {
        self.seated.retain(|s| *s != slot.0);
    }
    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], _dt: f32) {
        self.steps.push(inputs.to_vec());
    }
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        vec![viewer.0, self.steps.len() as u8]
    }
    fn take_events(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.pending_events)
    }
    fn resync_client(&mut self, slot: u8) {
        self.resynced.push(slot);
    }
    fn say(&mut self, slot: PlayerSlot, text: &str) {
        self.said.push((slot.0, text.to_owned()));
    }
    fn protect_joiner(&mut self, slot: u8) {
        self.protected.push(slot);
    }
    fn let_go(&mut self, slot: PlayerSlot) {
        self.let_go.push(slot.0);
    }
    fn set_away(&mut self, _slot: PlayerSlot, away: bool) {
        self.away = away;
    }
}

fn input(yaw: f32) -> NetInput {
    NetInput {
        yaw,
        ..NetInput::default()
    }
}

const TICK: f32 = 1.0 / 60.0;

fn input_event(slot: u8, tick: u32, yaw: f32) -> HostLinkEvent {
    HostLinkEvent::Input {
        slot,
        tick,
        bytes: encode_input(&input(yaw)).to_vec(),
    }
}

#[test]
fn a_join_seats_a_player_and_a_leave_removes_them() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.link_mut().incoming.push(HostLinkEvent::Joined {
        slot: 1,
        name: "Ann".into(),
    });
    rt.frame(&mut game, &NetInput::default(), 0.0, 0);
    assert_eq!(game.seated, [1]);
    assert_eq!(rt.clients().collect::<Vec<_>>(), [1]);
    rt.link_mut().incoming.push(HostLinkEvent::Left { slot: 1 });
    rt.frame(&mut game, &NetInput::default(), 0.0, 0);
    assert!(game.seated.is_empty());
}

#[test]
fn a_full_game_kicks_the_newcomer() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame {
        full: true,
        ..FakeGame::default()
    };
    rt.link_mut().incoming.push(HostLinkEvent::Joined {
        slot: 2,
        name: "Bob".into(),
    });
    rt.frame(&mut game, &NetInput::default(), 0.0, 0);
    assert_eq!(rt.link().kicked, [2]);
}

/// T08-183: names that are the same once they are cleaned get a number, and one the console keeps out does not come back at once.
#[test]
fn a_second_player_of_a_name_gets_a_number_and_a_ban_holds() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    for (slot, name) in [(1, "Sam"), (2, "sam "), (3, "Sam")] {
        let name = name.into();
        (rt.link_mut().incoming).push(HostLinkEvent::Joined { slot, name });
    }
    rt.frame(&mut game, &NetInput::default(), 0.0, 0);
    let names = |rt: &HostRuntime<FakeHostLink>| -> Vec<String> {
        rt.remotes.values().map(|r| r.name.clone()).collect()
    };
    assert_eq!(names(&rt), ["Sam", "sam (2)", "Sam (3)"]);
    assert_eq!(rt.ban(2).as_deref(), Some("sam (2)"));
    rt.link_mut().incoming.push(HostLinkEvent::Left { slot: 2 });
    let name = "Sam (2)".into();
    (rt.link_mut().incoming).push(HostLinkEvent::Joined { slot: 2, name });
    rt.frame(&mut game, &NetInput::default(), 0.0, 1);
    assert_eq!(names(&rt), ["Sam", "Sam (3)"]);
    assert_eq!(rt.link().kicked, [2, 2]);
}

/// T08-178: whoever is voted out stays out by the address, whatever name he comes back with; one who played from the same
/// address then does not go with him.
#[test]
fn a_vote_keeps_out_the_one_it_was_about_and_not_who_shares_the_address() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    let home = std::net::IpAddr::from([203, 0, 113, 7]);
    let away = std::net::IpAddr::from([203, 0, 113, 8]);
    let mut join = |rt: &mut HostRuntime<FakeHostLink>, slot: u8, name: &str, from, now_us| {
        rt.link_mut().origins.insert(slot, from);
        rt.link_mut().incoming.push(HostLinkEvent::Joined {
            slot,
            name: name.into(),
        });
        rt.frame(&mut game, &NetInput::default(), 0.0, now_us);
        let sits = rt.clients().any(|s| s == slot);
        rt.link_mut().incoming.push(HostLinkEvent::Left { slot });
        sits
    };
    for (slot, name, from) in [(1, "Ann", home), (2, "Bob", home), (3, "Cid", away)] {
        assert!(join(&mut rt, slot, name, from, 0));
        rt.link_mut().incoming.clear();
    }
    assert_eq!(rt.vote_out(1).as_deref(), Some("Ann"));
    for slot in 1..4 {
        rt.link_mut().incoming.push(HostLinkEvent::Left { slot });
    }
    assert!(!join(&mut rt, 1, "Ann", home, 1));
    assert!(!join(&mut rt, 1, "Zed", home, 2), "another name");
    assert!(join(&mut rt, 1, "bob", home, 3), "who played with him");
    assert!(join(&mut rt, 1, "Cid", away, 4));
    assert!(join(&mut rt, 1, "Ann", home, 11 * MINUTE_US), "in time");
}

#[test]
fn inputs_reach_step_in_tick_order_and_the_host_is_first() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.link_mut().incoming.extend([
        HostLinkEvent::Joined {
            slot: 1,
            name: "A".into(),
        },
        input_event(1, 1, 0.1),
        input_event(1, 2, 0.2),
        input_event(1, 2, 0.9), // a repeat is dropped
        input_event(1, 3, 0.3),
    ]);
    for _ in 0..3 {
        rt.frame(&mut game, &input(5.0), TICK, 0);
    }
    assert_eq!(game.steps.len(), 3);
    let yaws: Vec<f32> = game.steps.iter().map(|s| s[1].1.yaw).collect();
    assert_eq!(yaws, [0.1, 0.2, 0.3]);
    assert!(game.steps.iter().all(|s| s[0].0 == PlayerSlot::HOST));
    assert_eq!(rt.tick(), 3);
}

#[test]
fn a_silent_player_repeats_their_last_input_without_pressing_again() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    let mut pressed_input = input(1.0);
    pressed_input.pressed = pressed::USE;
    rt.link_mut().incoming.extend([
        HostLinkEvent::Joined {
            slot: 1,
            name: "A".into(),
        },
        HostLinkEvent::Input {
            slot: 1,
            tick: 1,
            bytes: encode_input(&pressed_input).to_vec(),
        },
    ]);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(game.steps[0][1].1.pressed, pressed::USE);
    assert_eq!(game.steps[1][1].1.pressed, 0);
    assert_eq!(game.steps[1][1].1.yaw, 1.0);
}

/// T08-114: a guest whose line is dead holds nothing for longer than ten seconds; one who loads holds nothing yet.
#[test]
fn a_player_who_is_silent_for_ten_seconds_lets_go_of_what_he_holds() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.link_mut().incoming.push(HostLinkEvent::Joined {
        slot: 1,
        name: "A".into(),
    });
    let mut run = |rt: &mut HostRuntime<FakeHostLink>, ticks: u32| {
        for _ in 0..ticks {
            rt.frame(&mut game, &NetInput::default(), TICK, 0);
        }
        game.let_go.clone()
    };
    assert!(run(&mut rt, 1300).is_empty(), "he loads");
    rt.link_mut().incoming.extend([
        HostLinkEvent::Ready { slot: 1, stamp: 1 },
        input_event(1, 1, 0.0),
    ]);
    assert!(
        run(&mut rt, 590).is_empty(),
        "a silence his line may come back from"
    );
    assert_eq!(run(&mut rt, 20), [1]);
}

/// T08-180: who loads is away, and who is silent for three seconds, until he is heard again.
#[test]
fn a_player_who_loads_or_is_silent_is_away() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.link_mut().incoming.push(HostLinkEvent::Joined {
        slot: 1,
        name: "A".into(),
    });
    let mut run = |rt: &mut HostRuntime<FakeHostLink>, ticks: u32| {
        for _ in 0..ticks {
            rt.frame(&mut game, &NetInput::default(), TICK, 0);
        }
        game.away
    };
    assert!(run(&mut rt, 2), "he loads");
    rt.link_mut().incoming.extend([
        HostLinkEvent::Ready { slot: 1, stamp: 1 },
        input_event(1, 1, 0.0),
    ]);
    assert!(!run(&mut rt, 170), "a hitch");
    assert!(run(&mut rt, 20));
    rt.link_mut().incoming.push(input_event(1, 2, 0.0));
    assert!(!run(&mut rt, 2), "back again");
}

#[test]
fn snapshots_go_out_at_the_snapshot_rate_with_the_acked_input() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.link_mut().incoming.extend([
        HostLinkEvent::Joined {
            slot: 1,
            name: "A".into(),
        },
        HostLinkEvent::Ready { slot: 1, stamp: 1 },
        input_event(1, 1, 0.0),
    ]);
    // One second of frames at 60 Hz.
    for _ in 0..60 {
        rt.frame(&mut game, &NetInput::default(), TICK, 0);
    }
    let sent = &rt.link().snapshots;
    assert_eq!(sent.len(), SNAPSHOT_HZ as usize);
    assert!(sent.iter().all(|s| s.0 == 1 && s.2 == 1));
    assert_eq!(sent[0].1, 2);
    assert_eq!(sent[1].1, 4);
}

#[test]
fn game_events_are_forwarded_once() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame {
        pending_events: vec![vec![7], vec![8]],
        ..FakeGame::default()
    };
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(rt.link().events, [vec![7], vec![8]]);
}

#[test]
fn a_long_frame_runs_a_bounded_number_of_ticks() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.frame(&mut game, &NetInput::default(), 10.0, 0);
    assert_eq!(game.steps.len(), MAX_CATCH_UP as usize);
}

/// T03-107: a frame at 144 a second runs a tick in 60 of its 144; what the player pressed in the others was dropped.
#[test]
fn a_press_or_a_tap_in_a_frame_that_runs_no_tick_reaches_the_next_tick() {
    let frame = 1.0 / 144.0;
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    // The first frame runs no tick.
    let press = NetInput {
        pressed: pressed::USE | pressed::GRENADE,
        buttons: held::FIRE | held::CROUCH,
        ..NetInput::default()
    };
    rt.frame(&mut game, &press, frame, 0);
    assert!(game.steps.is_empty(), "no tick yet");
    assert!(rt.ahead() > 0.0 && rt.ahead() < TICK);
    // The keys are up again by the next frames.
    let mut frames = 0;
    while game.steps.is_empty() {
        rt.frame(&mut game, &NetInput::default(), frame, 0);
        frames += 1;
        assert!(frames < 10, "a tick runs");
    }
    let first = game.steps[0][0].1;
    assert_eq!(first.pressed, pressed::USE | pressed::GRENADE, "the press");
    assert_eq!(
        first.buttons,
        held::FIRE,
        "the tap of the fire key, and not a crouch that was let go"
    );
    // And once: the next ticks have none of it.
    while game.steps.len() < 3 {
        rt.frame(&mut game, &NetInput::default(), frame, 0);
    }
    for step in &game.steps[1..] {
        assert_eq!(step[0].1.pressed, 0);
        assert_eq!(step[0].1.buttons, 0);
    }
    // A frame that runs two ticks gives the press to the first only, and a held key to both.
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    let both = NetInput {
        pressed: pressed::USE,
        buttons: held::FIRE,
        ..NetInput::default()
    };
    rt.frame(&mut game, &both, 2.0 * TICK, 0);
    assert_eq!(game.steps.len(), 2);
    assert_eq!(game.steps[0][0].1.pressed, pressed::USE);
    assert_eq!(game.steps[1][0].1.pressed, 0);
    assert_eq!(game.steps[1][0].1.buttons, held::FIRE);
}

#[test]
fn a_button_let_go_in_a_frame_without_a_tick_does_not_stay_on_for_one_more() {
    let mut since = SinceTick::default();
    let down = NetInput {
        buttons: held::FIRE,
        ..NetInput::default()
    };
    let up = NetInput::default();
    // Held through a tick, then let go in a frame that runs the next one.
    since.note(&down);
    assert_eq!(since.first_tick(&down).buttons, held::FIRE);
    since.note(&down);
    since.note(&up);
    assert_eq!(since.first_tick(&up).buttons, 0, "held, not tapped");
    // Down and up again between two ticks is a tap.
    since.note(&down);
    since.note(&up);
    assert_eq!(since.first_tick(&up).buttons, held::FIRE, "a tap");
    since.note(&up);
    assert_eq!(since.first_tick(&up).buttons, 0, "and once");
}

#[test]
fn a_client_keeps_a_press_of_a_frame_without_a_tick_for_the_next_tick_too() {
    let frame = 1.0 / 144.0;
    let mut rt = ClientRuntime::new(FakeClientLink::default());
    let mut game = FakeReplica::default();
    rt.link_mut().incoming.extend([
        ClientLinkEvent::Connected { slot: 1 },
        announce_event(1, "1_1_jungle"),
        ClientLinkEvent::Snapshot {
            tick: 4,
            acked_input_tick: 0,
            bytes: vec![1],
        },
    ]);
    rt.frame(&mut game, &NetInput::default(), frame, 0);
    // That frame ran no tick, or one: count from here.
    let before = rt.link().sent.len();
    let press = NetInput {
        pressed: pressed::USE,
        buttons: held::JUMP,
        ..NetInput::default()
    };
    // Frames until one runs a tick: the press is made in the frame that does not.
    let mut sent = None;
    for n in 0..8 {
        let local = if n == 0 { press } else { NetInput::default() };
        rt.frame(&mut game, &local, frame, 0);
        if rt.link().sent.len() > before {
            sent = rt.link().sent.last().cloned();
            break;
        }
    }
    let input = decode_input(&sent.expect("a tick ran").1).unwrap();
    assert_eq!(input.pressed & pressed::USE, pressed::USE);
    assert_eq!(input.buttons & held::JUMP, held::JUMP);
}

#[derive(Default)]
struct FakeClientLink {
    incoming: Vec<ClientLinkEvent>,
    sent: Vec<(u32, Vec<u8>)>,
}

impl ClientLink for FakeClientLink {
    fn poll(&mut self, _now_us: u64) -> Vec<ClientLinkEvent> {
        std::mem::take(&mut self.incoming)
    }
    fn send_input(&mut self, tick: u32, bytes: &[u8]) {
        self.sent.push((tick, bytes.to_vec()));
    }
    fn disconnect(&mut self) {}
    fn flush(&mut self, _now_us: u64) {}
}

#[derive(Default)]
struct FakeReplica {
    local: Option<u8>,
    predicted: Vec<u32>,
    snapshots: Vec<(u32, u32)>,
    events: Vec<Vec<u8>>,
}

impl CoopReplica for FakeReplica {
    fn become_replica(&mut self, local: PlayerSlot) {
        self.local = Some(local.0);
    }
    fn predict(&mut self, tick: u32, _input: &NetInput, _dt: f32) {
        self.predicted.push(tick);
    }
    fn apply_snapshot(&mut self, tick: u32, acked: u32, _bytes: &[u8]) {
        self.snapshots.push((tick, acked));
    }
    fn apply_event(&mut self, bytes: &[u8]) {
        self.events.push(bytes.to_vec());
    }
}

#[test]
fn a_client_waits_for_the_host_then_predicts_sends_and_applies() {
    let mut rt = ClientRuntime::new(FakeClientLink::default());
    let mut game = FakeReplica::default();
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(*rt.state(), ConnState::Connecting);
    assert!(rt.link().sent.is_empty());

    rt.link_mut().incoming.extend([
        ClientLinkEvent::Connected { slot: 2 },
        announce_event(1, "1_1_jungle"),
        ClientLinkEvent::Snapshot {
            tick: 4,
            acked_input_tick: 0,
            bytes: vec![1],
        },
        ClientLinkEvent::Event { bytes: vec![9] },
    ]);
    rt.frame(&mut game, &input(0.5), TICK, 0);
    rt.frame(&mut game, &input(0.5), TICK, 0);
    assert_eq!(game.local, Some(2));
    assert_eq!(*rt.state(), ConnState::Connected(PlayerSlot(2)));
    assert_eq!(game.snapshots, [(4, 0)]);
    assert_eq!(game.events, [vec![9]]);
    assert_eq!(game.predicted, [1, 2]);
    let sent = &rt.link().sent;
    assert_eq!(sent.len(), 2);
    assert_eq!(decode_input(&sent[1].1).unwrap().yaw, 0.5);
}

#[test]
fn refusal_and_loss_are_reported() {
    let mut rt = ClientRuntime::new(FakeClientLink::default());
    let mut game = FakeReplica::default();
    rt.link_mut().incoming.push(ClientLinkEvent::Refused {
        reason: "full".into(),
    });
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(*rt.state(), ConnState::Refused("full".into()));
    rt.link_mut().incoming.push(ClientLinkEvent::Disconnected {
        reason: "timeout".into(),
    });
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(*rt.state(), ConnState::Lost("timeout".into()));
    assert!(game.predicted.is_empty());
}

#[test]
fn play_input_and_net_input_round_trip() {
    let play = PlayInput {
        movement: ss2_core::math::Vec3::new(1.0, 0.0, -1.0),
        jump: true,
        sprint: true,
        fire: true,
        use_object: true,
        ..PlayInput::default()
    };
    let net = net_from_play(&play, 1.5, -0.25, pressed::RELOAD, 3, 99);
    assert_eq!(net.movement, [127, 0, -127]);
    assert_eq!(net.pressed, pressed::USE | pressed::RELOAD);
    let wire = decode_input(&encode_input(&net)).unwrap();
    assert_eq!(wire, net);
    let back = play_from_net(&wire);
    assert!(back.jump && back.sprint && back.fire && back.use_object);
    assert!(!back.crouch && !back.alt_fire);
    assert_eq!(back.movement.x, 1.0);
    assert_eq!(back.movement.z, -1.0);
}

#[test]
fn a_broken_input_is_refused() {
    assert!(decode_input(&[0; 5]).is_none());
    let mut bytes = encode_input(&NetInput::default());
    bytes[3..7].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(decode_input(&bytes).is_none());
}

fn args(list: &[&str]) -> Result<(Option<CoopArgs>, Vec<String>), String> {
    extract_args(list.iter().map(|s| (*s).to_owned()).collect())
}

#[test]
fn the_command_line_flags_are_read() {
    let (a, rest) = args(&["--level", "x", "--host", "--name", "Ann"]).unwrap();
    assert_eq!(
        a,
        Some(CoopArgs {
            role: CoopRole::Host { port: DEFAULT_PORT },
            name: "Ann".into(),
            dedicated: false,
            max_players: None,
            password: String::new(),
        })
    );
    assert_eq!(rest, ["--level", "x"]);
    let (a, _) = args(&["--host", "1234"]).unwrap();
    assert_eq!(a.unwrap().role, CoopRole::Host { port: 1234 });
    let (a, rest) = args(&["--connect", "10.0.0.2"]).unwrap();
    assert_eq!(
        a.unwrap().role,
        CoopRole::Client {
            addr: "10.0.0.2:25600".into()
        }
    );
    assert_eq!(rest, ["--connect", "10.0.0.2"]);
    assert_eq!(args(&["--level", "x"]).unwrap().0, None);
    assert!(args(&["--host", "--connect", "a"]).is_err());
    assert!(args(&["--host", "0"]).is_err());
    // T08-004: a server is a host; the port may be named.
    let (a, rest) = args(&["--dedicated", "--level", "x"]).unwrap();
    let a = a.unwrap();
    assert!(a.dedicated);
    assert_eq!(a.role, CoopRole::Host { port: DEFAULT_PORT });
    assert_eq!(rest, ["--level", "x"]);
    let (a, _) = args(&["--host", "1234", "--dedicated"]).unwrap();
    assert_eq!(a.unwrap().role, CoopRole::Host { port: 1234 });
    assert!(args(&["--dedicated", "--connect", "a"]).is_err());
    // T08-090: the password.
    let (a, rest) = args(&["--dedicated", "--password", "pw"]).unwrap();
    assert_eq!(a.unwrap().password, "pw");
    assert!(rest.is_empty());
    assert!(args(&["--password", "pw"]).is_err());
    assert!(args(&["--host", "--password"]).is_err());
}

#[test]
fn how_many_can_play_is_chosen_on_the_command_line() {
    let players = |list: &[&str]| args(list).map(|(a, _)| a.unwrap().max_players);
    assert_eq!(players(&["--host"]), Ok(None));
    assert_eq!(players(&["--host", "--max-players", "8"]), Ok(Some(8)));
    assert_eq!(players(&["--dedicated", "--max-players", "7"]), Ok(Some(7)));
    assert_eq!(players(&["--dedicated", "--max-players", "1"]), Ok(Some(1)));
    // A host at home is one of the eight; the seat of a server stays empty.
    for list in [
        &["--host", "--max-players", "1"][..],
        &["--host", "--max-players", "9"],
        &["--dedicated", "--max-players", "8"],
        &["--dedicated", "--max-players", "0"],
        &["--dedicated", "--max-players", "many"],
        &["--dedicated", "--max-players"],
        &["--max-players", "4"],
        &["--connect", "a", "--max-players", "4"],
    ] {
        assert!(players(list).unwrap_err().contains("--max-players"));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// T08-049: the level announcement.
// ---------------------------------------------------------------------------------------------------------------

fn announce_event(counter: u32, level: &str) -> ClientLinkEvent {
    ClientLinkEvent::Event {
        bytes: LevelAnnounce {
            counter,
            level: level.into(),
            mark: None,
        }
        .encode(),
    }
}

fn snapshot_event(counter: u8, tick: u32) -> ClientLinkEvent {
    ClientLinkEvent::Snapshot {
        tick,
        acked_input_tick: 0,
        bytes: vec![counter, 7],
    }
}

#[test]
fn the_announcement_round_trips_and_other_events_are_not_one() {
    let a = LevelAnnounce {
        counter: 300,
        level: "1_2_ApproachingVillage".into(),
        mark: None,
    };
    assert_eq!(LevelAnnounce::decode(&a.encode()), Some(a));
    assert_eq!(LevelAnnounce::decode(&[23, 1, 2, 3, 4, 5, 6]), None);
    assert_eq!(LevelAnnounce::decode(&[ANNOUNCE_TAG, 1]), None);
}

#[test]
fn a_joining_client_is_told_the_level_before_its_first_snapshot() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.begin_level(&mut game, "1_1_jungle");
    rt.link_mut().incoming.extend([
        HostLinkEvent::Joined {
            slot: 1,
            name: "Ann".into(),
        },
        HostLinkEvent::Ready { slot: 1, stamp: 2 },
    ]);
    for _ in 0..6 {
        rt.frame(&mut game, &NetInput::default(), TICK, 0);
    }
    let told: Vec<LevelAnnounce> = rt
        .link()
        .events
        .iter()
        .filter_map(|e| LevelAnnounce::decode(e))
        .collect();
    assert!(
        told.iter()
            .all(|a| a.level == "1_1_jungle" && a.counter == 2)
    );
    assert!(!told.is_empty());
    // The snapshots carry the counter.
    let snap = &rt.link().snapshots[0];
    assert_eq!(snap.3[0], 2);
}

#[test]
fn a_level_change_seats_the_clients_again_resets_baselines_and_announces() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut old = FakeGame::default();
    rt.begin_level(&mut old, "1_1_jungle");
    rt.link_mut().incoming.extend([
        HostLinkEvent::Joined {
            slot: 1,
            name: "Ann".into(),
        },
        HostLinkEvent::Joined {
            slot: 2,
            name: "Bob".into(),
        },
        input_event(1, 1, 0.5),
    ]);
    rt.frame(&mut old, &NetInput::default(), 0.0, 0);
    let before = rt.link().events.len();

    let mut next = FakeGame::default();
    rt.begin_level(&mut next, "1_2_ApproachingVillage");
    assert_eq!(next.seated, [1, 2]);
    assert_eq!(rt.link().resets, 2);
    assert_eq!(rt.clients().collect::<Vec<_>>(), [1, 2]);
    let last = LevelAnnounce::decode(&rt.link().events[before]).unwrap();
    assert_eq!(last.level, "1_2_ApproachingVillage");
    assert_eq!(last.counter, rt.level().unwrap().counter);
    // A restart of the same level is a new start too.
    let again = rt.level().unwrap().counter;
    rt.begin_level(&mut next, "1_2_ApproachingVillage");
    assert_eq!(rt.level().unwrap().counter, again + 1);
    // The old level's queued input does not leak into the new one.
    rt.frame(&mut next, &NetInput::default(), TICK, 0);
    assert_eq!(next.steps[0][1].1, NetInput::default());
}

#[test]
fn a_client_that_cannot_be_seated_in_the_next_level_is_kicked() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut old = FakeGame::default();
    rt.link_mut().incoming.push(HostLinkEvent::Joined {
        slot: 1,
        name: "Ann".into(),
    });
    rt.frame(&mut old, &NetInput::default(), 0.0, 0);
    let mut next = FakeGame {
        full: true,
        ..FakeGame::default()
    };
    rt.begin_level(&mut next, "b");
    assert_eq!(rt.link().kicked, [1]);
    assert_eq!(rt.clients().count(), 0);
}

#[test]
fn a_client_gets_the_announcement_before_any_snapshot_is_applied() {
    let mut rt = ClientRuntime::new(FakeClientLink::default()).manual_adopt();
    let mut game = FakeReplica::default();
    rt.link_mut()
        .incoming
        .extend([ClientLinkEvent::Connected { slot: 1 }, snapshot_event(1, 3)]);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert!(
        game.snapshots.is_empty(),
        "no level yet: nothing is applied"
    );
    rt.link_mut()
        .incoming
        .extend([announce_event(1, "1_1_jungle"), snapshot_event(1, 4)]);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    // The app saw the announcement name the level it loaded.
    assert_eq!(
        rt.pending_level().map(|a| a.level.as_str()),
        Some("1_1_jungle")
    );
    rt.adopt_announced();
    rt.link_mut().incoming.push(snapshot_event(1, 5));
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(game.snapshots, [(5, 0)]);
}

#[test]
fn a_new_level_start_makes_the_client_drop_the_old_levels_snapshots() {
    let mut rt = ClientRuntime::new(FakeClientLink::default());
    let mut game = FakeReplica::default();
    rt.link_mut().incoming.extend([
        ClientLinkEvent::Connected { slot: 1 },
        announce_event(1, "a"),
        snapshot_event(1, 1),
    ]);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(game.snapshots.len(), 1);
    assert!(rt.pending_level().is_none());

    // The host moves on. Until the client has its new game, the old game stops predicting and
    // the new level's snapshots and events are not applied to it.
    rt.link_mut().incoming.extend([
        announce_event(2, "b"),
        snapshot_event(2, 9),
        ClientLinkEvent::Event { bytes: vec![5] },
    ]);
    let predicted = game.predicted.len();
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(rt.pending_level().map(|a| a.level.as_str()), Some("b"));
    assert_eq!(game.snapshots.len(), 1);
    assert!(game.events.is_empty());
    assert_eq!(game.predicted.len(), predicted);

    // Loading: the link is kept up, snapshots are dropped.
    rt.link_mut().incoming.push(snapshot_event(2, 10));
    rt.idle(0);
    assert_eq!(game.snapshots.len(), 1);

    // The new game takes the same seat; the old level's late snapshots are dropped, the new level's are applied.
    let mut fresh = FakeReplica::default();
    rt.rebind(&mut fresh);
    assert_eq!(fresh.local, Some(1));
    assert!(rt.pending_level().is_none());
    rt.link_mut()
        .incoming
        .extend([snapshot_event(1, 8), snapshot_event(2, 11)]);
    rt.frame(&mut fresh, &NetInput::default(), TICK, 0);
    assert_eq!(fresh.snapshots, [(11, 0)]);
    assert_eq!(*rt.state(), ConnState::Connected(PlayerSlot(1)));
}

// ---- T08-059: hostile peers ----------------------------------------------------------------------------------------

#[test]
fn a_level_name_from_the_host_is_never_a_path() {
    for bad in [
        "../../etc/passwd",
        "..",
        "a/b",
        "a\\b",
        "C:\\x",
        "/abs",
        "a\0b",
        &"x".repeat(MAX_LEVEL_NAME + 1),
    ] {
        let mut out = vec![ANNOUNCE_TAG];
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(bad.len() as u16).to_le_bytes());
        out.extend_from_slice(bad.as_bytes());
        assert_eq!(LevelAnnounce::decode(&out), None, "{bad:?}");
    }
    for ok in ["", "1_1_jungle", "1_2_ApproachingVillage", "Level 3-b"] {
        let a = LevelAnnounce {
            counter: 1,
            level: ok.into(),
            mark: None,
        };
        assert_eq!(LevelAnnounce::decode(&a.encode()), Some(a), "{ok:?}");
    }
    // A length that lies.
    assert_eq!(
        LevelAnnounce::decode(&[ANNOUNCE_TAG, 1, 0, 0, 0, 0xff, 0xff, b'a']),
        None
    );
}

#[test]
fn player_names_are_cleaned() {
    assert_eq!(sanitize_player_name("Sam", 1), "Sam");
    assert_eq!(sanitize_player_name("", 1), "Player 2");
    assert_eq!(sanitize_player_name("  \u{7}\n\t ", 2), "Player 3");
    assert_eq!(sanitize_player_name("Sa\u{0}m\r\n", 1), "Sam");
    let long = sanitize_player_name(&"\u{e9}".repeat(100), 1);
    assert_eq!(long.chars().count(), MAX_PLAYER_NAME_CHARS);
}

#[test]
fn a_joining_name_is_cleaned_before_the_game_sees_it() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.link_mut().incoming.push(HostLinkEvent::Joined {
        slot: 1,
        name: "\u{1b}[31m".into(),
    });
    rt.frame(&mut game, &NetInput::default(), 0.0, 0);
    assert_eq!(game.names.last().map(String::as_str), Some("[31m"));
}

#[test]
fn the_fire_sequence_goes_over_the_wire_and_any_value_is_an_honest_one() {
    for fire_seq in [0u8, 1, 77, 255] {
        let input = NetInput {
            fire_seq,
            view_tick: 90,
            ..NetInput::default()
        };
        assert_eq!(decode_input(&encode_input(&input)), Some(input));
    }
}

#[test]
fn input_decoding_refuses_everything_an_honest_client_cannot_send() {
    let ok = NetInput::default();
    assert_eq!(decode_input(&encode_input(&ok)), Some(ok));
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    for _ in 0..20_000 {
        let n = {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 40) as usize
        };
        let bytes: Vec<u8> = (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as u8
            })
            .collect();
        if let Some(input) = decode_input(&bytes) {
            assert!(input.is_sane());
            assert_eq!(bytes.len(), NET_INPUT_BYTES);
        }
    }
    for bad in [f32::NAN, f32::INFINITY, 9.0] {
        let mut i = ok;
        i.pitch = bad;
        assert_eq!(decode_input(&encode_input(&i)), None);
    }
}

// ---- T08-013b: a joiner's stream waits for its "ready" ------------------------------------------------------------

fn join(rt: &mut HostRuntime<FakeHostLink>, game: &mut FakeGame, slot: u8) {
    rt.link_mut().incoming.push(HostLinkEvent::Joined {
        slot,
        name: "Ann".into(),
    });
    rt.frame(game, &NetInput::default(), TICK, 0);
}

#[test]
fn a_joiner_gets_no_snapshots_and_is_protected_until_it_is_ready() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.begin_level(&mut game, "1_1_jungle");
    join(&mut rt, &mut game, 1);
    assert_eq!(rt.loading().collect::<Vec<_>>(), [1]);
    for _ in 0..60 {
        rt.frame(&mut game, &NetInput::default(), TICK, 0);
    }
    assert!(
        rt.link().snapshots.is_empty(),
        "nothing is streamed to a loading client"
    );
    assert!(
        game.protected.len() >= 60,
        "its body is kept safe every tick"
    );
    assert!(game.resynced.is_empty());
    // Ready for another level start, or from a seat that is not here: ignored.
    rt.link_mut().incoming.extend([
        HostLinkEvent::Ready { slot: 1, stamp: 1 },
        HostLinkEvent::Ready { slot: 3, stamp: 2 },
    ]);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(rt.loading().collect::<Vec<_>>(), [1]);
    // The right stamp: the stream starts over with a whole snapshot.
    rt.link_mut()
        .incoming
        .push(HostLinkEvent::Ready { slot: 1, stamp: 2 });
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(rt.loading().count(), 0);
    assert_eq!(game.resynced, [1]);
    assert_eq!(rt.link().slot_resets, [1]);
    let protected = game.protected.len();
    for _ in 0..30 {
        rt.frame(&mut game, &NetInput::default(), TICK, 0);
    }
    assert_eq!(
        game.protected.len(),
        protected,
        "protection by the host's rule only, from now on"
    );
    assert!(!rt.link().snapshots.is_empty());
    // A repeated Ready changes nothing.
    rt.link_mut()
        .incoming
        .push(HostLinkEvent::Ready { slot: 1, stamp: 2 });
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(game.resynced, [1]);
}

#[test]
fn a_level_change_holds_every_clients_stream_until_it_is_ready_for_the_new_level() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut old = FakeGame::default();
    rt.begin_level(&mut old, "1_1_jungle");
    join(&mut rt, &mut old, 1);
    rt.link_mut()
        .incoming
        .push(HostLinkEvent::Ready { slot: 1, stamp: 2 });
    for _ in 0..10 {
        rt.frame(&mut old, &NetInput::default(), TICK, 0);
    }
    assert!(!rt.link().snapshots.is_empty());
    let mut next = FakeGame::default();
    rt.begin_level(&mut next, "1_2_ApproachingVillage");
    assert_eq!(rt.loading().collect::<Vec<_>>(), [1]);
    let sent = rt.link().snapshots.len();
    for _ in 0..30 {
        rt.frame(&mut next, &NetInput::default(), TICK, 0);
    }
    assert_eq!(rt.link().snapshots.len(), sent);
    // Ready for the old start does not count.
    rt.link_mut()
        .incoming
        .push(HostLinkEvent::Ready { slot: 1, stamp: 2 });
    rt.frame(&mut next, &NetInput::default(), TICK, 0);
    assert_eq!(rt.loading().count(), 1);
    rt.link_mut()
        .incoming
        .push(HostLinkEvent::Ready { slot: 1, stamp: 3 });
    rt.frame(&mut next, &NetInput::default(), TICK, 0);
    assert_eq!(rt.loading().count(), 0);
    assert_eq!(next.resynced, [1]);
}

#[test]
fn a_joiner_that_never_says_ready_is_streamed_to_after_the_timeout() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    join(&mut rt, &mut game, 1);
    for _ in 0..10 {
        rt.frame(&mut game, &NetInput::default(), TICK, 1_000_000);
    }
    assert!(rt.link().snapshots.is_empty());
    for _ in 0..10 {
        rt.frame(&mut game, &NetInput::default(), TICK, READY_TIMEOUT_US + 10);
    }
    assert!(!rt.link().snapshots.is_empty());
    assert_eq!(game.resynced, [1]);
}

/// T08-081: a waiting client says "ready" with every frame; a host that is busy with something else keeps one.
#[test]
fn a_busy_host_keeps_one_ready_of_each_seat() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.begin_level(&mut game, "1_1_jungle");
    join(&mut rt, &mut game, 1);
    for _ in 0..100 {
        rt.link_mut()
            .incoming
            .push(HostLinkEvent::Ready { slot: 1, stamp: 2 });
        rt.idle(0);
    }
    assert_eq!(rt.deferred_len(), 1);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(rt.loading().count(), 0);
}

/// T10-018b: the host throws out the player of a seat, and nobody else.
#[test]
fn the_host_throws_a_player_out_by_his_seat() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    for (slot, name) in [(1, "Ann"), (2, "Bo")] {
        let name = name.into();
        let event = HostLinkEvent::Joined { slot, name };
        rt.link_mut().incoming.push(event);
    }
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(rt.kick(3), None);
    assert_eq!(rt.kick(0), None, "the host stays");
    assert_eq!(rt.kick(2).as_deref(), Some("Bo"));
    assert_eq!(rt.link().kicked, [2]);
}

/// T08-021b: broken inputs never reach the game, and a client that keeps sending them is thrown out, once.
#[test]
fn a_client_that_keeps_sending_broken_inputs_is_thrown_out() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    let mut broken = encode_input(&input(0.0)).to_vec();
    broken[3..7].copy_from_slice(&f32::NAN.to_le_bytes());
    rt.link_mut().incoming.push(HostLinkEvent::Joined {
        slot: 1,
        name: "A".into(),
    });
    let send = |rt: &mut HostRuntime<FakeHostLink>, ticks: std::ops::Range<u32>| {
        for tick in ticks {
            let bytes = broken.clone();
            let event = HostLinkEvent::Input {
                slot: 1,
                tick,
                bytes,
            };
            rt.link_mut().incoming.push(event);
        }
    };
    send(&mut rt, 1..MAX_REFUSED_INPUTS);
    rt.link_mut().incoming.push(input_event(1, 500, 0.7));
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert!(rt.link().kicked.is_empty(), "a few are only dropped");
    assert_eq!(game.steps[0][1].1.yaw, 0.7, "the good one is used");
    send(&mut rt, 501..520);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(rt.link().kicked, [1]);
    assert!(game.steps.iter().flatten().all(|(_, i)| i.is_sane()));
}

/// T10-014b: the host passes on what a player says, but not a flood, and nothing that is no text.
#[test]
fn what_a_player_says_is_passed_on_but_not_a_flood() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    let said = |text: &[u8]| HostLinkEvent::Said {
        slot: 1,
        bytes: text.to_vec(),
    };
    rt.link_mut().incoming.push(said(b"nobody sits here"));
    rt.link_mut().incoming.push(HostLinkEvent::Joined {
        slot: 1,
        name: "A".into(),
    });
    rt.link_mut().incoming.push(said(&[0xff, 0xfe]));
    rt.link_mut().incoming.extend((0..20).map(|_| said(b"hi")));
    rt.frame(&mut game, &NetInput::default(), TICK, 10_000_000);
    assert_eq!(game.said, vec![(1, "hi".to_owned()); 5]);
    // A second later there is room for one more.
    rt.link_mut().incoming.extend((0..3).map(|_| said(b"yo")));
    rt.frame(&mut game, &NetInput::default(), TICK, 11_000_000);
    assert_eq!(game.said.len(), 6);
}

/// T08-113: a level is announced once; a player who was away then hears of it when he is back, and has all his time to
/// load it.
#[test]
fn who_comes_back_is_told_the_level_again() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.begin_level(&mut game, "a");
    join(&mut rt, &mut game, 1);
    rt.begin_level(&mut game, "b");
    let before = rt.link().events.len();
    let late = READY_TIMEOUT_US - 1;
    rt.link_mut()
        .incoming
        .push(HostLinkEvent::Rejoined { slot: 1 });
    rt.frame(&mut game, &NetInput::default(), TICK, late);
    let told: Vec<_> = rt.link().events[before..]
        .iter()
        .filter_map(|b| LevelAnnounce::decode(b))
        .collect();
    assert_eq!(told, [rt.level().unwrap().clone()]);
    for _ in 0..10 {
        rt.frame(&mut game, &NetInput::default(), TICK, late + 1000);
    }
    assert!(rt.link().snapshots.is_empty(), "he is loading");
    // From a seat that is not here: nothing.
    rt.link_mut()
        .incoming
        .push(HostLinkEvent::Rejoined { slot: 5 });
    rt.frame(&mut game, &NetInput::default(), TICK, late);
    assert_eq!(rt.link().events.len(), before + 1);
}

/// T08-113: the connection comes back while the client's game stands (a movie, a level that goes to the graphics card):
/// the game hears of its seat, which may be another, when it goes on.
#[test]
fn a_seat_given_while_the_game_stood_is_told_when_it_goes_on() {
    let mut rt = ClientRuntime::new(FakeClientLink::default());
    let mut game = FakeReplica::default();
    let connected = |slot| ClientLinkEvent::Connected { slot };
    rt.link_mut()
        .incoming
        .extend([connected(1), announce_event(1, "a")]);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(game.local, Some(1));
    rt.link_mut().incoming.push(connected(2));
    rt.idle(0);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(game.local, Some(2));
}

/// T08-113: a flood of the host's events (a player who comes back gets those of ten seconds at once) is cut, the level
/// among them is not.
#[test]
fn a_level_announced_in_a_flood_of_events_is_heard() {
    let mut rt = ClientRuntime::new(FakeClientLink::default()).manual_adopt();
    let mut game = FakeReplica::default();
    let link = rt.link_mut();
    link.incoming.push(ClientLinkEvent::Connected { slot: 1 });
    let small = || ClientLinkEvent::Event { bytes: vec![5] };
    link.incoming
        .extend((0..MAX_EVENTS_PER_FRAME + 10).map(|_| small()));
    link.incoming.push(announce_event(1, "a"));
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(rt.announced().unwrap().level, "a");
}

// ---- T08-147: a guest on a poor link ------------------------------------------------------------------------------

fn seat_in(buttons: u16, pressed: u16) -> NetInput {
    NetInput {
        buttons,
        pressed,
        ..NetInput::default()
    }
}

fn input_of(tick: u32, input: &NetInput) -> HostLinkEvent {
    HostLinkEvent::Input {
        slot: 1,
        tick,
        bytes: encode_input(input).to_vec(),
    }
}

fn late_of(tick: u32, input: &NetInput) -> HostLinkEvent {
    HostLinkEvent::LateInput {
        slot: 1,
        tick,
        bytes: encode_input(input).to_vec(),
    }
}

/// A host with one client in seat 1, ready and streaming, which has sent nothing yet.
fn ready_seat() -> (HostRuntime<FakeHostLink>, FakeGame) {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    join(&mut rt, &mut game, 1);
    rt.link_mut()
        .incoming
        .push(HostLinkEvent::Ready { slot: 1, stamp: 1 });
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(rt.loading().count(), 0);
    (rt, game)
}

fn tick(rt: &mut HostRuntime<FakeHostLink>, game: &mut FakeGame) -> NetInput {
    rt.frame(game, &NetInput::default(), TICK, 0);
    game.steps.last().expect("a tick ran")[1].1
}

/// What the guest's seat was given on the last tick.
#[test]
fn what_a_late_input_pressed_is_done_on_the_next_tick_and_once() {
    let (mut rt, mut game) = ready_seat();
    rt.link_mut()
        .incoming
        .extend([input_of(10, &input(0.1)), input_of(11, &input(0.1))]);
    tick(&mut rt, &mut game);
    tick(&mut rt, &mut game);
    // The packet of tick 5 came after tick 11 was played: it pressed use and a grenade, and tapped fire, looking elsewhere.
    let late = NetInput {
        pressed: pressed::USE | pressed::GRENADE,
        buttons: held::FIRE,
        yaw: 0.7,
        view_tick: 99,
        fire_seq: 3,
        ..NetInput::default()
    };
    rt.link_mut().incoming.push(late_of(5, &late));
    let done = tick(&mut rt, &mut game);
    assert_eq!(done.pressed, pressed::USE | pressed::GRENADE);
    assert_eq!(done.buttons, held::FIRE, "the tap, for one tick");
    assert_eq!(
        (done.yaw, done.view_tick, done.fire_seq),
        (0.7, 99, 3),
        "the shot goes where it was aimed, from the view it was made at"
    );
    let after = tick(&mut rt, &mut game);
    assert_eq!((after.pressed, after.buttons), (0, 0), "once");
    assert_eq!(after.yaw, 0.1, "and he looks where his last input said");
    // The same input again (a copy that got through) is not another press.
    rt.link_mut().incoming.push(late_of(5, &late));
    let again = tick(&mut rt, &mut game);
    assert_eq!((again.pressed, again.buttons), (0, 0));
}

/// T08-182: a burst longer than the queue is merged; a shot in the part that is merged away is still fired, for one tick.
#[test]
fn a_quick_shot_in_a_late_burst_is_not_lost() {
    let (mut rt, mut game) = ready_seat();
    let fire = NetInput {
        buttons: held::FIRE | held::CROUCH,
        ..input(0.1)
    };
    rt.link_mut().incoming.push(input_of(10, &fire));
    let after = (11..20).map(|t| input_of(t, &input(0.1)));
    rt.link_mut().incoming.extend(after);
    assert_eq!(tick(&mut rt, &mut game).buttons, held::FIRE);
    assert_eq!(tick(&mut rt, &mut game).buttons, 0);
}

#[test]
fn a_late_input_taps_only_what_the_host_did_not_see_go_down() {
    let (mut rt, mut game) = ready_seat();
    let down = seat_in(held::FIRE | held::JUMP, 0);
    rt.link_mut().incoming.extend([
        input_of(10, &down),
        // Tick 12 never came; 13 did, and the button is down in it too.
        input_of(13, &down),
    ]);
    tick(&mut rt, &mut game);
    // Held on through the late tick 11 (the one before it has the buttons down): no tap.
    rt.link_mut().incoming.push(late_of(11, &down));
    let held_on = tick(&mut rt, &mut game);
    assert_eq!(held_on.buttons, held::FIRE | held::JUMP, "as held, no more");
    // Down in the late tick 12 and fire down in tick 13 too, which the host saw go down: only the jump is still to do.
    let (mut rt, mut game) = ready_seat();
    rt.link_mut().incoming.extend([
        input_of(10, &idle_in()),
        input_of(13, &seat_in(held::FIRE, 0)),
    ]);
    tick(&mut rt, &mut game);
    rt.link_mut().incoming.push(late_of(12, &down));
    let seen = tick(&mut rt, &mut game);
    assert_eq!(seen.buttons, held::FIRE | held::JUMP, "the jump is tapped");
    let next = tick(&mut rt, &mut game);
    assert_eq!(next.buttons, held::FIRE, "and for that one tick only");
    // A tap in the late tick with nothing down before it and nothing known after it is a tap.
    let (mut rt, mut game) = ready_seat();
    rt.link_mut().incoming.push(input_of(10, &idle_in()));
    tick(&mut rt, &mut game);
    rt.link_mut().incoming.push(late_of(8, &down));
    let tapped = tick(&mut rt, &mut game);
    assert_eq!(tapped.buttons, held::FIRE | held::JUMP);
    assert_eq!(tick(&mut rt, &mut game).buttons, 0);
}

fn idle_in() -> NetInput {
    NetInput::default()
}

/// A late input of a seat whose client loads the level, or of one that is not here, is of no use.
#[test]
fn a_late_input_of_a_loading_or_a_missing_seat_is_dropped() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    join(&mut rt, &mut game, 1);
    let press = seat_in(0, pressed::USE);
    rt.link_mut().incoming.extend([
        late_of(3, &press),
        HostLinkEvent::LateInput {
            slot: 5,
            tick: 3,
            bytes: encode_input(&press).to_vec(),
        },
    ]);
    let done = tick(&mut rt, &mut game);
    assert_eq!(done.pressed, 0, "he is still loading");
}

/// T08-147: the host holds what a silent guest held for a short while only, as long as the guest's own frame runs on.
#[test]
fn a_silent_guest_walks_on_for_a_moment_and_then_stands_still() {
    let (mut rt, mut game) = ready_seat();
    let walking = NetInput {
        movement: [0, 127, 0],
        buttons: held::FIRE | held::JUMP | held::SPRINT | held::CROUCH,
        yaw: 1.5,
        ..NetInput::default()
    };
    rt.link_mut().incoming.push(input_of(1, &walking));
    assert_eq!(tick(&mut rt, &mut game).movement, [0, 127, 0]);
    for n in 1..=REPEAT_HELD_TICKS {
        let held_on = tick(&mut rt, &mut game);
        assert_eq!(held_on.movement, [0, 127, 0], "silent tick {n}");
        assert_eq!(held_on.buttons, walking.buttons, "silent tick {n}");
    }
    let stopped = tick(&mut rt, &mut game);
    assert_eq!(stopped.movement, [0; 3], "he does not walk on");
    assert_eq!(
        stopped.buttons,
        held::CROUCH,
        "no shot, no jump, no sprint: he only stays as he stands"
    );
    assert_eq!(stopped.yaw, 1.5, "and looks where he looked");
    for _ in 0..SILENT_RELEASE_TICKS {
        tick(&mut rt, &mut game);
    }
    assert_eq!(
        tick(&mut rt, &mut game).buttons,
        0,
        "later he lets go of all"
    );
}

/// T08-147: the guest's own machine runs the ticks the host repeats for it, so that both walked the same distance.
#[test]
fn a_client_runs_as_many_ticks_of_a_long_frame_as_the_host_repeats() {
    let mut rt = ClientRuntime::new(FakeClientLink::default());
    let mut game = FakeReplica::default();
    rt.link_mut().incoming.extend([
        ClientLinkEvent::Connected { slot: 1 },
        announce_event(1, "1_1_jungle"),
        ClientLinkEvent::Snapshot {
            tick: 4,
            acked_input_tick: 0,
            bytes: vec![1],
        },
    ]);
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    let before = game.predicted.len();
    rt.frame(&mut game, &NetInput::default(), 2.0, 0);
    assert_eq!(game.predicted.len() - before, CLIENT_CATCH_UP as usize);
    assert_eq!(rt.link().sent.len() - before, CLIENT_CATCH_UP as usize);
    // And what is left of the time is dropped, not owed.
    let before = game.predicted.len();
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(game.predicted.len() - before, 1);
}

fn protections(game: &FakeGame) -> usize {
    game.protected.len()
}

/// T08-147: a seat silent for a second is kept from harm like a joiner who is loading, until it speaks again.
#[test]
fn a_seat_that_fell_silent_is_shielded_until_it_speaks() {
    let (mut rt, mut game) = ready_seat();
    let base = protections(&game);
    rt.link_mut().incoming.push(input_of(1, &idle_in()));
    tick(&mut rt, &mut game);
    for _ in 0..(SILENT_SHIELD_AFTER_TICKS - 1) {
        tick(&mut rt, &mut game);
    }
    assert_eq!(
        protections(&game),
        base,
        "a lost packet or a hitch is no reason"
    );
    for _ in 0..30 {
        tick(&mut rt, &mut game);
    }
    assert!(
        protections(&game) >= base + 30,
        "from the second on, every tick"
    );
    let shielded = protections(&game);
    // He speaks again: the shield is let go of (the grace of a newcomer still runs on in the game).
    let mut next = 100;
    rt.link_mut().incoming.push(input_of(next, &idle_in()));
    tick(&mut rt, &mut game);
    for _ in 0..10 {
        next += 1;
        rt.link_mut().incoming.push(input_of(next, &idle_in()));
        tick(&mut rt, &mut game);
    }
    assert_eq!(protections(&game), shielded);
}

/// A player cannot pull the plug to be untouchable: one shield, then none for a while.
#[test]
fn a_shield_for_silence_is_given_once_in_a_while_and_for_a_while_only() {
    let (mut rt, mut game) = ready_seat();
    let base = protections(&game);
    let mut label = 0;
    let mut speak = |rt: &mut HostRuntime<FakeHostLink>, game: &mut FakeGame, ticks: u32| {
        for _ in 0..ticks {
            label += 1;
            rt.link_mut().incoming.push(input_of(label, &idle_in()));
            tick(rt, game);
        }
    };
    speak(&mut rt, &mut game, 5);
    let silent = |rt: &mut HostRuntime<FakeHostLink>, game: &mut FakeGame, ticks: u32| {
        for _ in 0..ticks {
            tick(rt, game);
        }
    };
    // A long silence: the shield ends after 20 s, and does not come back before the seat is given up.
    silent(&mut rt, &mut game, 40 * TICK_HZ);
    assert_eq!(
        protections(&game) - base,
        (SILENT_SHIELD_MAX_TICKS) as usize,
        "20 seconds of shield and no more"
    );
    // He is back for a moment and gone again: he does not get another one at once.
    speak(&mut rt, &mut game, 5);
    let shielded = protections(&game);
    silent(&mut rt, &mut game, 10 * TICK_HZ);
    assert_eq!(protections(&game), shielded, "cooling off");
    // 40 s after the first one ended, he may have one again.
    speak(&mut rt, &mut game, 5);
    let mut spoken = 0;
    while spoken < SILENT_SHIELD_COOLDOWN_TICKS {
        speak(&mut rt, &mut game, 60);
        spoken += 60;
    }
    silent(&mut rt, &mut game, 3 * TICK_HZ);
    assert!(protections(&game) > shielded, "and now it is time");
}

/// T08-147: the events a client has not got to in a frame wait for the next one, in order, and none is lost.
#[test]
fn a_client_that_is_behind_with_the_events_catches_up_and_loses_none() {
    let mut rt = ClientRuntime::new(FakeClientLink::default());
    let mut game = FakeReplica::default();
    let event = |n: u32| ClientLinkEvent::Event {
        bytes: ss2_game::play::coop_replication::NetEvent::Message(n.to_string()).encode(),
    };
    rt.link_mut().incoming.extend([
        ClientLinkEvent::Connected { slot: 1 },
        announce_event(1, "1_1_jungle"),
    ]);
    rt.link_mut().incoming.extend((0..600).map(event));
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(game.events.len(), MAX_EVENTS_PER_FRAME);
    assert_eq!(rt.backlog_len(), 600 - MAX_EVENTS_PER_FRAME);
    // More come while these wait; they come after them.
    rt.link_mut().incoming.extend((600..700).map(event));
    for _ in 0..3 {
        rt.frame(&mut game, &NetInput::default(), TICK, 0);
    }
    let seen = game.events.clone();
    let wanted: Vec<_> = (0..700)
        .map(|n| match event(n) {
            ClientLinkEvent::Event { bytes } => bytes,
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(seen, wanted, "every one, once, in the order they were sent");
    assert_eq!(rt.backlog_len(), 0);
}

#[test]
fn a_backlog_that_grows_without_end_drops_sounds_and_sparks_and_keeps_the_key_events() {
    use ss2_game::play::coop_replication::NetEvent;
    let mut rt = ClientRuntime::new(FakeClientLink::default());
    let mut game = FakeReplica::default();
    let spark = |n: u32| ClientLinkEvent::Event {
        bytes: NetEvent::Sound {
            name: format!("s{n}"),
            at: ss2_core::math::Vec3::ZERO,
        }
        .encode(),
    };
    let key = |n: u32| ClientLinkEvent::Event {
        bytes: NetEvent::Message(format!("key {n}")).encode(),
    };
    rt.link_mut().incoming.extend([
        ClientLinkEvent::Connected { slot: 1 },
        announce_event(1, "1_1_jungle"),
    ]);
    // 6000 sparks with a key event in every 500th place and one at the very end.
    for n in 0..6000 {
        let e = if n % 500 == 0 { key(n) } else { spark(n) };
        rt.link_mut().incoming.push(e);
    }
    rt.link_mut().incoming.push(key(6000));
    for _ in 0..40 {
        rt.frame(&mut game, &NetInput::default(), TICK, 0);
    }
    assert_eq!(rt.backlog_len(), 0, "all of it was got through");
    let keys: Vec<_> = game
        .events
        .iter()
        .filter_map(|b| match NetEvent::decode(b) {
            Some(NetEvent::Message(text)) => Some(text),
            _ => None,
        })
        .collect();
    let wanted: Vec<_> = (0..=12).map(|k| format!("key {}", k * 500)).collect();
    assert_eq!(keys, wanted, "no key event lost");
    assert!(
        game.events.len() < 6013 && game.events.len() >= MAX_BACKLOG,
        "some sparks were let go: {}",
        game.events.len()
    );
}

/// What waits was said in the level before.
#[test]
fn the_events_that_wait_are_dropped_when_the_game_is_a_new_level() {
    let mut rt = ClientRuntime::new(FakeClientLink::default());
    let mut game = FakeReplica::default();
    rt.link_mut().incoming.extend([
        ClientLinkEvent::Connected { slot: 1 },
        announce_event(1, "1_1_jungle"),
    ]);
    rt.link_mut()
        .incoming
        .extend((0..700u32).map(|n| ClientLinkEvent::Event {
            bytes: vec![9, n as u8],
        }));
    rt.frame(&mut game, &NetInput::default(), TICK, 0);
    assert_eq!(game.events.len(), MAX_EVENTS_PER_FRAME);
    assert!(rt.backlog_len() > 0);
    let mut fresh = FakeReplica::default();
    rt.rebind(&mut fresh);
    assert_eq!(rt.backlog_len(), 0);
    rt.frame(&mut fresh, &NetInput::default(), TICK, 0);
    assert!(fresh.events.is_empty(), "nothing of the old level");
}

/// T08-163: on a server a player who does nothing for twenty minutes gives his seat up; one who does or says anything keeps it, and
/// so does everybody in a game somebody hosts at home.
#[test]
fn a_player_who_does_nothing_loses_his_seat_on_a_server() {
    for server in [true, false] {
        let mut rt = HostRuntime::new(FakeHostLink::default()).send_idle_away(server);
        let mut game = FakeGame::default();
        for slot in 1..=4 {
            let name = format!("P{slot}");
            let joined = HostLinkEvent::Joined { slot, name };
            rt.link_mut().incoming.push(joined);
        }
        let mut away_at = Vec::new();
        for tick in 1..=IDLE_TICKS + IDLE_AGAIN_TICKS + 600 {
            // 1 stands in a menu, 2 looks around now and then, 3 only talks, 4 sends nothing at all.
            let mut same = input(0.5);
            same.view_tick = tick;
            let events = &mut rt.link_mut().incoming;
            events.push(HostLinkEvent::Input {
                slot: 1,
                tick,
                bytes: encode_input(&same).to_vec(),
            });
            events.push(input_event(2, tick, (tick / 30_000) as f32));
            if tick % 30_000 == 0 {
                let bytes = b"still here".to_vec();
                events.push(HostLinkEvent::Said { slot: 3, bytes });
            }
            rt.frame(&mut game, &NetInput::default(), TICK * 1.0001, 0);
            game.steps.clear();
            if rt.link().kicked.len() > away_at.len() {
                away_at.push(rt.tick());
            }
        }
        let mut away = rt.link().kicked.clone();
        away.sort_unstable();
        // T08-181: twice, for this link lets nobody go: his line may be away at the very moment.
        assert_eq!(away, if server { vec![1, 1, 4, 4] } else { vec![] });
        // By the game's clock, to the tick: 4 never did a thing, the first input of 1 was one.
        let when = [0, 1, IDLE_AGAIN_TICKS, IDLE_AGAIN_TICKS + 1].map(|t| IDLE_TICKS + t);
        assert_eq!(away_at, if server { &when[..] } else { &[] });
    }
}

/// T08-025b: a recording is asked for like a host to join, and with none.
#[test]
fn a_recording_is_played_by_its_flag() {
    let parse = |words: &[&str]| extract_args(words.iter().map(|w| (*w).to_owned()).collect());
    let (args, rest) = parse(&["--replay", "C:/a b/x.ss2replay", "--portable"]).unwrap();
    assert_eq!(rest, ["--portable"]);
    let CoopRole::Client { addr } = args.unwrap().role else {
        panic!("a client");
    };
    assert_eq!(addr, "recording:C:/a b/x.ss2replay");
    assert!(parse(&["--replay"]).is_err());
    assert!(parse(&["--replay", "a", "--replay", "b"]).is_err());
    assert!(parse(&["--replay", "a", "--host"]).is_err());
    assert!(parse(&["--replay", "a", "--connect", "h"]).is_err());
}
