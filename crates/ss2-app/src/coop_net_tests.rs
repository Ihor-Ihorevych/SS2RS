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
    cfg.mod_hash = level_hash("1_1_jungle");
    let mut host = HostRuntime::new(NetHostLink::new(HostEndpoint::new(ht, cfg)));
    let mut client = client_over(ct, server, "Ann", "1_1_jungle", 0);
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

#[test]
fn a_client_on_another_level_is_refused() {
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut cfg = HostConfig::new(handshake());
    cfg.mod_hash = level_hash("1_1_jungle");
    let mut host = HostRuntime::new(NetHostLink::new(HostEndpoint::new(ht, cfg)));
    let mut client = client_over(ct, server, "Bob", "other", 0);
    let (mut hg, mut cg) = (Host::default(), Replica::default());
    let mut now = 0u64;
    for _ in 0..30 {
        now += 16_667;
        host.frame(&mut hg, &NetInput::default(), 1.0 / 60.0, now);
        client.frame(&mut cg, &NetInput::default(), 1.0 / 60.0, now);
    }
    assert!(matches!(client.state(), ConnState::Refused(_)));
    assert!(hg.seated.is_empty());
}
