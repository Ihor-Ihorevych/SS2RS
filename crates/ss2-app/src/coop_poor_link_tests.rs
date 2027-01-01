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
    /// The host's tick now.
    tick: u32,
    /// How many ticks before it the guest's picture was, for every tick that knows.
    behind: Vec<u32>,
}

impl CoopHost for ToyHost {
    fn add_player(&mut self, _slot: PlayerSlot, _name: &str) -> bool {
        true
    }
    fn remove_player(&mut self, _slot: PlayerSlot) {}
    fn set_host_tick(&mut self, tick: u32) {
        self.tick = tick;
    }
    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], dt: f32) {
        if let Some((_, i)) = inputs.iter().find(|(s, _)| s.0 == 1) {
            if i.view_tick != 0 {
                self.behind.push(self.tick.saturating_sub(i.view_tick));
            }
            self.seat.push(*i);
            self.x += f32::from(i.movement[1]) / 127.0 * SPEED * dt;
        }
    }
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        // The first four bytes are what they were; the body's place follows (T08-150: a guest compares it).
        let mut bytes = vec![viewer.0, 1, 2, 3];
        bytes.extend_from_slice(&self.x.to_le_bytes());
        bytes
    }
    fn take_events(&mut self) -> Vec<Vec<u8>> {
        Vec::new()
    }
}

#[derive(Default)]
struct ToyReplica {
    x: f32,
    /// Where the guest's own prediction had the body after each tick it ran.
    after: std::collections::BTreeMap<u32, f32>,
    /// T08-150: snapshots whose acknowledged tick could be compared, and the corrections (the host's body was not where the
    /// guest had predicted it, more than a centimetre off).
    checks: u32,
    off: u32,
    /// The biggest difference, metres.
    worst: f32,
}

impl CoopReplica for ToyReplica {
    fn become_replica(&mut self, _local: PlayerSlot) {}
    fn predict(&mut self, tick: u32, input: &NetInput, dt: f32) {
        self.x += f32::from(input.movement[1]) / 127.0 * SPEED * dt;
        self.after.insert(tick, self.x);
        while self.after.len() > 256 {
            self.after.pop_first();
        }
    }
    fn apply_snapshot(&mut self, _tick: u32, acked: u32, bytes: &[u8]) {
        let Some(host) = bytes.get(4..8).and_then(|b| <[u8; 4]>::try_from(b).ok()) else {
            return;
        };
        let Some(mine) = self.after.get(&acked) else {
            return;
        };
        self.checks += 1;
        let delta = f32::from_le_bytes(host) - mine;
        let difference = delta.abs();
        self.worst = self.worst.max(difference);
        if difference > 0.01 {
            // What the real prediction does: it takes the host's word for where the body was and goes on from there.
            self.off += 1;
            self.x += delta;
            for v in self.after.values_mut() {
                *v += delta;
            }
        }
    }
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

/// T08-196: a shot is judged by what its shooter saw, which is further back than the round trip: the picture is drawn with a
/// margin against jitter and the inputs are sent with another.
#[test]
fn the_view_of_a_slow_player_is_within_the_hosts_memory() {
    for (latency_us, jitter_us) in [
        (50_000, 10_000),
        (100_000, 40_000),
        (150_000, 40_000),
        (200_000, 40_000),
    ] {
        let mut rig = Rig::new(line(latency_us, jitter_us), line(latency_us, jitter_us), 11);
        rig.run(300, &idle());
        rig.hg.behind.clear();
        for _ in 0..1200 {
            let mut local = idle();
            if let Some(t) = rig.client.link().render_time_us() {
                local.view_tick = ss2_game::play::coop_predict::tick_at_us(t);
            }
            rig.frame(&local);
        }
        let mut behind = std::mem::take(&mut rig.hg.behind);
        behind.sort_unstable();
        let most = behind[behind.len() * 95 / 100];
        assert!(
            most <= ss2_game::play::coop_predict::MAX_REWIND_TICKS,
            "{latency_us} us each way: {most} ticks back"
        );
    }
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

/// T08-150: the first input of a guest who joins a host that has run for a while is labelled with the host's tick, not with
/// the first tick of all, which the host would throw away as long over.
#[test]
fn the_first_input_of_a_late_guest_meets_the_hosts_tick() {
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut host = host_over(ht);
    let mut hg = ToyHost::default();
    let mut now = 0;
    for _ in 0..600 {
        now += FRAME_US;
        host.frame(&mut hg, &NetInput::default(), DT, now);
    }
    let quiet = Impaired::asymmetric(ct, line(0, 0), line(0, 0), 1);
    let mut client = client_over(quiet, server, "Ann", now);
    let mut cg = ToyReplica::default();
    for _ in 0..240 {
        now += FRAME_US;
        host.frame(&mut hg, &NetInput::default(), DT, now);
        client.frame(&mut cg, &idle(), DT, now);
        let link = client.link();
        if link.last_wire != 0 {
            let host_tick = link.expected_host_tick().unwrap();
            assert!(
                u64::from(link.last_wire) >= host_tick,
                "label {} at the host's tick {host_tick}",
                link.last_wire
            );
            return;
        }
    }
    panic!("no input was sent");
}

/// T08-150: a guest who walks straight on a quiet line, with his machine drawing frames every `frame_us` microseconds (a
/// phone's 60 a second, a PC's 240), against a host that runs its loop every millisecond (a dedicated server): how many of the
/// snapshots find the host's body where the guest's own prediction put it at the input the snapshot acknowledges (those that do
/// not make a correction), and how far off the worst was.
fn quiet_walk(frame_us: u64, jitter_us: u64, hitch: bool) -> (u32, u32, f32) {
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut host = host_over(ht);
    let up = line(10_000, jitter_us);
    let down = line(10_000, jitter_us);
    let mut client = client_over(Impaired::asymmetric(ct, up, down, 5), server, "Ann", 0);
    let (mut hg, mut cg) = (ToyHost::default(), ToyReplica::default());
    let mut now = 0u64;
    let (mut next_host, mut next_client) = (0u64, 0u64);
    let (mut last_host, mut last_client) = (0u64, 0u64);
    let local = forward();
    // Forty seconds of play at 250 us a step; the first ten are the join and the settling.
    let end = 40_000_000u64;
    let from = 10_000_000u64;
    // With a hitch of the guest's machine of 50 ms at 20 s, only what follows it counts: the labels must settle again.
    let count_from = if hitch { 22_000_000u64 } else { from };
    let mut hitched = false;
    while now < end {
        if now >= next_host {
            let dt = (now - last_host) as f32 / 1e6;
            last_host = now;
            host.frame(&mut hg, &NetInput::default(), dt.max(1e-4), now);
            next_host += 1_000;
        }
        if hitch && !hitched && now >= 20_000_000 {
            hitched = true;
            next_client = now + 50_000;
        }
        if now >= next_client {
            let dt = (now - last_client) as f32 / 1e6;
            last_client = now;
            let input = if now < from { idle() } else { local };
            client.frame(&mut cg, &input, dt.max(1e-4), now);
            next_client += frame_us;
            if now < count_from {
                (cg.checks, cg.off, cg.worst) = (0, 0, 0.0);
            }
        }
        now += 250;
    }
    assert_eq!(*client.state(), ConnState::Connected(PlayerSlot(1)));
    (cg.checks, cg.off, cg.worst)
}

/// T08-150: the host's body is where the guest predicted it at every snapshot, on a quiet line, whatever his frame rate. The
/// labels of the guest's inputs (T08-147) were put ahead of the host's tick by an estimate that moved by a tick with the
/// frame the snapshot was read in, so that the stream of labels skipped one (the host stood a tick on its held keys) and the
/// guest then left one out; the snapshot that came between the two found the body one step off, over and over: most of a
/// walk's snapshots at 60 frames a second. (This toy has no walls and no bodies: on the old rule it shows the cycle after a
/// hitch of the guest's own machine, 132 of 475 snapshots corrected; the full game showed it on a quiet line too.)
#[test]
fn a_quiet_walk_is_predicted_at_every_snapshot() {
    let mut failed = Vec::new();
    for (frame_us, jitter_us, hitch) in [
        (16_667, 2_000, false),
        (8_333, 2_000, false),
        (4_250, 2_000, false),
        (16_667, 0, false),
        (16_667, 2_000, true),
        (4_250, 2_000, true),
    ] {
        let (checks, off, worst) = quiet_walk(frame_us, jitter_us, hitch);
        assert!(checks > 500, "{checks} snapshots compared");
        if off * 50 > checks {
            failed.push(format!(
                "frames of {frame_us} us, jitter {jitter_us}, hitch {hitch}: {off} of {checks} snapshots corrected, worst {worst} m"
            ));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
