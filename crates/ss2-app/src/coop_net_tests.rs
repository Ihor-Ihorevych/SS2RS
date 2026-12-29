use super::*;
use crate::coop_runtime::ConnState;
use ss2_game::coop::PlayerSlot;
use ss2_transport::LoopbackNet;

#[derive(Default)]
struct Host {
    seated: Vec<u8>,
    steps: usize,
    remote_yaws: Vec<f32>,
    events: Vec<Vec<u8>>,
}

impl CoopHost for Host {
    fn add_player(&mut self, slot: PlayerSlot, _name: &str) -> bool {
        self.seated.push(slot.0);
        true
    }
    fn remove_player(&mut self, slot: PlayerSlot) {
        self.seated.retain(|s| *s != slot.0);
    }
    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], _dt: f32) {
        self.steps += 1;
        if let Some((_, i)) = inputs.iter().find(|(s, _)| s.0 == 1) {
            self.remote_yaws.push(i.yaw);
        }
        if self.steps == 30 {
            self.events.push(vec![7]);
        }
    }
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        vec![viewer.0, 1, 2, 3]
    }
    fn take_events(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.events)
    }
}

#[derive(Default)]
struct Replica {
    local: Option<u8>,
    predicted: Vec<u32>,
    snapshots: Vec<(u32, u32)>,
    events: Vec<Vec<u8>>,
}

impl CoopReplica for Replica {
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
fn a_client_joins_over_the_loopback_and_both_directions_flow() {
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut cfg = HostConfig::new(handshake());
    cfg.mod_hash = MOD_HASH;
    let mut host = HostRuntime::new(NetHostLink::new(HostEndpoint::new(ht, cfg)));
    let mut client = client_over(ct, server, "Ann", 0);
    let (mut hg, mut cg) = (Host::default(), Replica::default());
    let dt = 1.0 / 60.0;
    let mut now = 0u64;
    let remote_input = NetInput {
        yaw: 0.75,
        ..NetInput::default()
    };
    for _ in 0..240 {
        now += 16_667;
        host.frame(&mut hg, &NetInput::default(), dt, now);
        client.frame(&mut cg, &remote_input, dt, now);
    }
    assert_eq!(*client.state(), ConnState::Connected(PlayerSlot(1)));
    assert_eq!(hg.seated, [1]);
    assert_eq!(cg.local, Some(1));
    assert!(
        hg.remote_yaws.iter().filter(|y| **y == 0.75).count() > 100,
        "the client's inputs reach step"
    );
    assert!(cg.snapshots.len() > 20, "snapshots reach the client");
    let acked = cg.snapshots.last().map_or(0, |s| s.1);
    assert!(
        acked > 0 && acked <= *cg.predicted.last().unwrap(),
        "{acked}"
    );
    assert_eq!(cg.events, [vec![7]]);
}

/// T08-049: the host changes level over a real endpoint pair; the client keeps its connection and seat, follows the
/// announcement, and the first snapshot of the new level is a whole one.
#[test]
fn a_client_follows_the_host_to_the_next_level_over_the_loopback() {
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut host = host_over(ht);
    host.begin_level(&mut Host::default(), "1_1_jungle");
    let mut client = client_over(ct, server, "Ann", 0).manual_adopt();
    let (mut hg, mut cg) = (Host::default(), Replica::default());
    let dt = 1.0 / 60.0;
    let mut now = 0u64;
    let mut frame = |host: &mut HostRuntime<NetHostLink<_>>,
                     hg: &mut Host,
                     client: &mut ClientRuntime<NetClientLink<_>>,
                     cg: &mut Replica,
                     n: usize| {
        for _ in 0..n {
            now += 16_667;
            host.frame(hg, &NetInput::default(), dt, now);
            client.frame(cg, &NetInput::default(), dt, now);
        }
    };
    frame(&mut host, &mut hg, &mut client, &mut cg, 60);
    // The announcement came before anything was applied, and the first level matches what the client loaded.
    assert!(cg.snapshots.is_empty());
    assert_eq!(client.pending_level().unwrap().level, "1_1_jungle");
    client.adopt_announced();
    frame(&mut host, &mut hg, &mut client, &mut cg, 60);
    assert!(!cg.snapshots.is_empty());
    let fulls = host.link().endpoint().stats().full_snapshots;

    // The host starts another level: a new session, the seat taken again, the level announced.
    let mut next = Host::default();
    host.begin_level(&mut next, "1_2_ApproachingVillage");
    assert_eq!(next.seated, [1]);
    let seen = cg.snapshots.len();
    frame(&mut host, &mut next, &mut client, &mut cg, 30);
    assert_eq!(
        client.pending_level().unwrap().level,
        "1_2_ApproachingVillage"
    );
    assert_eq!(
        cg.snapshots.len(),
        seen,
        "nothing of the new level reaches the old game"
    );
    // T08-013b: nothing is streamed to a client that is still loading the new level.
    assert_eq!(host.link().endpoint().stats().full_snapshots, fulls);

    let mut fresh = Replica::default();
    client.rebind(&mut fresh);
    assert_eq!(fresh.local, Some(1));
    frame(&mut host, &mut next, &mut client, &mut fresh, 60);
    assert!(!fresh.snapshots.is_empty());
    // It said it was ready and got a whole snapshot.
    assert!(host.link().endpoint().stats().full_snapshots > fulls);
    assert_eq!(*client.state(), ConnState::Connected(PlayerSlot(1)));
    assert!(host.clients().eq([1]));
}

/// T08-082: a loopback node that, while `noisy`, also hands out broken, cut and replayed copies of what arrived.
struct Noisy {
    inner: ss2_transport::LoopbackTransport,
    noisy: std::rc::Rc<std::cell::Cell<bool>>,
    rng: u64,
    queued: std::collections::VecDeque<(PeerId, Vec<u8>)>,
    seen: Vec<(PeerId, Vec<u8>)>,
}

impl Noisy {
    fn new(
        inner: ss2_transport::LoopbackTransport,
        noisy: &std::rc::Rc<std::cell::Cell<bool>>,
        seed: u64,
    ) -> Self {
        Self {
            inner,
            noisy: noisy.clone(),
            rng: seed,
            queued: std::collections::VecDeque::new(),
            seen: Vec::new(),
        }
    }

    fn below(&mut self, n: usize) -> usize {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % n.max(1) as u64) as usize
    }

    fn spoil(&mut self, mut bytes: Vec<u8>) -> Vec<u8> {
        for _ in 0..=self.below(4) {
            let at = self.below(bytes.len());
            bytes[at] = match self.below(3) {
                0 => 0xff,
                1 => 0,
                _ => self.below(256) as u8,
            };
        }
        if self.below(4) == 0 {
            let keep = 1 + self.below(bytes.len());
            bytes.truncate(keep);
        }
        bytes
    }
}

impl Transport for Noisy {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), ss2_transport::TransportError> {
        self.inner.send(to, bytes)
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        if let Some(next) = self.queued.pop_front() {
            return Some(next);
        }
        let (from, bytes) = self.inner.recv()?;
        if self.noisy.get() {
            self.seen.push((from, bytes.clone()));
            for _ in 0..2 {
                let old = self.below(self.seen.len());
                let (who, copy) = self.seen[old].clone();
                let copy = if self.below(5) == 0 {
                    copy
                } else {
                    self.spoil(copy)
                };
                // A goodbye or a refusal that reads well is obeyed, rightly: not what is tried here.
                if !matches!(copy.first(), Some(3 | 5)) {
                    self.queued.push_back((who, copy));
                }
            }
        }
        Some((from, bytes))
    }

    fn forget(&mut self, _peer: PeerId) {}
}

#[test]
fn broken_and_replayed_datagrams_stop_neither_the_host_nor_the_client() {
    for seed in 1..=20u64 {
        let noisy = std::rc::Rc::new(std::cell::Cell::new(false));
        let (ht, ct) = LoopbackNet::pair();
        let server = ht.peer_id();
        let mut host = host_over(Noisy::new(ht, &noisy, seed));
        let mut client = client_over(Noisy::new(ct, &noisy, seed ^ 0x55), server, "Ann", 0);
        let (mut hg, mut cg) = (Host::default(), Replica::default());
        let dt = 1.0 / 60.0;
        let mut now = 0u64;
        let input = NetInput {
            yaw: 0.75,
            ..NetInput::default()
        };
        let mut frames = |host: &mut HostRuntime<_>,
                          hg: &mut Host,
                          client: &mut ClientRuntime<_>,
                          cg: &mut Replica,
                          n: usize| {
            for _ in 0..n {
                now += 16_667;
                host.frame(hg, &NetInput::default(), dt, now);
                client.frame(cg, &input, dt, now);
                // Broken answers to its pings can make the host look like another one, whose level it loads.
                if client.pending_level().is_some() {
                    client.rebind(cg);
                }
            }
        };
        frames(&mut host, &mut hg, &mut client, &mut cg, 120);
        noisy.set(true);
        frames(&mut host, &mut hg, &mut client, &mut cg, 1200);
        noisy.set(false);
        // A broken tick may hold the stream back for some seconds, never for good.
        frames(&mut host, &mut hg, &mut client, &mut cg, 1200);
        let (snapshots, inputs) = (cg.snapshots.len(), hg.remote_yaws.len());
        frames(&mut host, &mut hg, &mut client, &mut cg, 120);
        assert_eq!(
            *client.state(),
            ConnState::Connected(PlayerSlot(1)),
            "{seed}"
        );
        assert!(
            cg.snapshots.len() > snapshots + 20,
            "seed {seed}: snapshots"
        );
        assert!(
            hg.remote_yaws[inputs..]
                .iter()
                .filter(|y| **y == 0.75)
                .count()
                > 60,
            "seed {seed}: inputs"
        );
    }
}

/// T13-041: the host says in its log that guests were refused for their mods, with its own mods, a few times and then once more.
#[test]
fn refusals_for_other_mods_are_logged_a_few_times_and_then_once() {
    let ours = ["Renovation".to_owned()];
    let mut logged = 0;
    assert!(mod_refusal_lines(&mut logged, 0, &ours).is_empty());
    let first = mod_refusal_lines(&mut logged, 1, &ours);
    assert_eq!(first.len(), 1);
    assert!(
        first[0].contains("Renovation") && first[0].contains("mods"),
        "{first:?}"
    );
    assert!(mod_refusal_lines(&mut 0, 1, &[])[0].contains("no mod"));
    // A flood of guests: the limit is reached, one line says so, and then nothing more.
    let flood = mod_refusal_lines(&mut logged, 1000, &ours);
    assert_eq!(flood.len(), MAX_MOD_REFUSALS_LOGGED as usize, "{flood:?}");
    assert!(flood.last().unwrap().contains("not logged"), "{flood:?}");
    assert!(mod_refusal_lines(&mut logged, 5, &ours).is_empty());
}
