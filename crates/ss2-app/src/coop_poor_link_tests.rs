//! T08-147: a guest on a poor link, played through the real endpoints over the loopback with a bad link in front of the
//! guest. A toy game stands in for the world: the host moves a seat's body by its movement input, the client predicts the
//! same, so that the two can be compared, and every input the host plays is kept.

use super::*;
use crate::coop_runtime::ConnState;
use ss2_game::coop::{PlayerSlot, held, pressed};
use ss2_net::netsim::LinkConfig;
use ss2_transport::{Impaired, LoopbackNet, LoopbackTransport};

/// Metres a second of the toy bodies at full forward.
const SPEED: f32 = 6.0;
const DT: f32 = 1.0 / 60.0;
const FRAME_US: u64 = 16_667;

#[derive(Default)]
struct ToyHost {
    /// How far the guest's body has gone, metres.
    x: f32,
    /// What the guest's seat was given on every tick.
    seat: Vec<NetInput>,
}

impl CoopHost for ToyHost {
    fn add_player(&mut self, _slot: PlayerSlot, _name: &str) -> bool {
        true
    }
    fn remove_player(&mut self, _slot: PlayerSlot) {}
    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], dt: f32) {
        if let Some((_, i)) = inputs.iter().find(|(s, _)| s.0 == 1) {
            self.seat.push(*i);
            self.x += f32::from(i.movement[1]) / 127.0 * SPEED * dt;
        }
    }
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        vec![viewer.0, 1, 2, 3]
    }
    fn take_events(&mut self) -> Vec<Vec<u8>> {
        Vec::new()
    }
}

#[derive(Default)]
struct ToyReplica {
    x: f32,
}

impl CoopReplica for ToyReplica {
    fn become_replica(&mut self, _local: PlayerSlot) {}
    fn predict(&mut self, _tick: u32, input: &NetInput, dt: f32) {
        self.x += f32::from(input.movement[1]) / 127.0 * SPEED * dt;
    }
    fn apply_snapshot(&mut self, _tick: u32, _acked: u32, _bytes: &[u8]) {}
    fn apply_event(&mut self, _bytes: &[u8]) {}
}

struct Rig {
    host: HostRuntime<NetHostLink<LoopbackTransport>>,
    client: ClientRuntime<NetClientLink<Impaired<LoopbackTransport>>>,
    hg: ToyHost,
    cg: ToyReplica,
    now: u64,
}

impl Rig {
    fn new(up: LinkConfig, down: LinkConfig, seed: u64) -> Self {
        let (ht, ct) = LoopbackNet::pair();
        let server = ht.peer_id();
        let mut rig = Self {
            host: host_over(ht),
            client: client_over(Impaired::asymmetric(ct, up, down, seed), server, "Ann", 0),
            hg: ToyHost::default(),
            cg: ToyReplica::default(),
            now: 0,
        };
        rig.run(240, &idle());
        assert_eq!(*rig.client.state(), ConnState::Connected(PlayerSlot(1)));
        rig
    }

    /// One frame of both machines.
    fn frame(&mut self, local: &NetInput) {
        self.now += FRAME_US;
        self.host
            .frame(&mut self.hg, &NetInput::default(), DT, self.now);
        self.client.frame(&mut self.cg, local, DT, self.now);
    }

    fn run(&mut self, frames: usize, local: &NetInput) {
        for _ in 0..frames {
            self.frame(local);
        }
    }

    /// A frame of the host while the guest's machine does not run.
    fn host_only(&mut self) {
        self.now += FRAME_US;
        self.host
            .frame(&mut self.hg, &NetInput::default(), DT, self.now);
    }

    /// The guest's machine runs one frame that took `seconds`.
    fn long_client_frame(&mut self, local: &NetInput, seconds: f32) {
        self.client.frame(&mut self.cg, local, seconds, self.now);
    }
}

fn idle() -> NetInput {
    NetInput::default()
}

fn forward() -> NetInput {
    NetInput {
        movement: [0, 127, 0],
        ..NetInput::default()
    }
}

fn line(latency_us: u64, jitter_us: u64) -> LinkConfig {
    LinkConfig {
        latency_us,
        jitter_us,
        ..LinkConfig::default()
    }
}

/// T08-147: what is pressed or tapped in one input is done once on the host, even when the packet of that input comes after
/// its tick, as on a line that jitters by more than the margin the inputs are sent with (a third of a second here, a phone
/// on a loaded cell). Before, a press in a late packet
/// was thrown away with it: a door that did not open, a grenade that was predicted and never thrown, a shot lost.
#[test]
fn what_a_guest_presses_reaches_the_host_on_a_line_that_jitters() {
    let mut rig = Rig::new(line(30_000, 300_000), line(30_000, 20_000), 7);
    rig.run(300, &idle());
    let (mut uses, mut taps) = (0u32, 0u32);
    for frame in 0..2400 {
        let mut local = idle();
        if frame % 15 == 0 {
            local.pressed = pressed::USE;
            uses += 1;
        }
        // A tap: the button is down for this frame only.
        if frame % 15 == 7 {
            local.buttons = held::FIRE;
            taps += 1;
        }
        rig.frame(&local);
    }
    rig.run(240, &idle());
    let seat = &rig.hg.seat;
    let got_uses = seat
        .iter()
        .filter(|i| i.pressed & pressed::USE != 0)
        .count() as u32;
    let mut got_taps = 0;
    let mut before = 0;
    for i in seat {
        if i.buttons & held::FIRE != 0 && before & held::FIRE == 0 {
            got_taps += 1;
        }
        before = i.buttons;
    }
    assert!(
        got_uses >= uses * 97 / 100,
        "{got_uses} of {uses} presses came"
    );
    assert!(
        got_uses <= uses,
        "a press is done once: {got_uses} of {uses}"
    );
    assert!(
        got_taps >= taps * 90 / 100,
        "{got_taps} of {taps} taps came"
    );
    assert!(got_taps <= taps, "a tap is done once: {got_taps} of {taps}");
}

/// The error of the guest's own prediction, metres, after a walk, a stall of the guest's machine of `seconds`, and a walk on.
fn stall_error(seconds: f32) -> f32 {
    let mut rig = Rig::new(line(15_000, 0), line(15_000, 0), 3);
    rig.run(180, &forward());
    let ticks = (seconds * 60.0) as usize;
    for _ in 0..ticks {
        rig.host_only();
    }
    rig.long_client_frame(&forward(), seconds);
    rig.run(120, &forward());
    // Everything in flight lands.
    rig.run(180, &idle());
    (rig.hg.x - rig.cg.x).abs()
}

/// T08-147: while the guest's machine hitches, the host does not walk his body further than he predicts his own. A hitch of
/// 200 ms left them 0.7 m apart (measured with the old numbers), because the host went on with the held keys for half a second
/// and the client ran on for five ticks only.
#[test]
fn a_hitch_of_the_guest_leaves_both_bodies_where_they_were() {
    let none = stall_error(0.0);
    assert!(none < 0.25, "no hitch: {none} m apart");
    for seconds in [0.1, 0.2, 0.5, 2.0] {
        let error = stall_error(seconds);
        assert!(
            error < none + 0.25,
            "a hitch of {seconds} s leaves the bodies {error} m apart"
        );
    }
}
