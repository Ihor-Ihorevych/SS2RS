use super::*;

#[derive(Default)]
struct FakeHostLink {
    incoming: Vec<HostLinkEvent>,
    snapshots: Vec<(u8, u32, u32, Vec<u8>)>,
    events: Vec<Vec<u8>>,
    kicked: Vec<u8>,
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
    fn flush(&mut self, _now_us: u64) {}
}

#[derive(Default)]
struct FakeGame {
    seated: Vec<u8>,
    steps: Vec<Vec<(PlayerSlot, NetInput)>>,
    full: bool,
    pending_events: Vec<Vec<u8>>,
}

impl CoopHost for FakeGame {
    fn add_player(&mut self, slot: PlayerSlot, _name: &str) -> bool {
        if self.full {
            return false;
        }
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

#[test]
fn snapshots_go_out_at_the_snapshot_rate_with_the_acked_input() {
    let mut rt = HostRuntime::new(FakeHostLink::default());
    let mut game = FakeGame::default();
    rt.link_mut().incoming.extend([
        HostLinkEvent::Joined {
            slot: 1,
            name: "A".into(),
        },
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
            name: "Ann".into()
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
}
