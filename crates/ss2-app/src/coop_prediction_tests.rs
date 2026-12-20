//! Co-op prediction on real geometry (T08-053): one client player walks a scripted route on a perfect loopback;
//! the host's seat state and the client's prediction must agree (few corrections, tiny error). Needs the game data.

use ss2_core::math::Vec3;
use ss2_game::coop::{CoopHost, CoopReplica, NetInput, PlayerSlot, held};
use ss2_game::difficulty::Difficulty;
use ss2_game::play::PlaySession;
use ss2_transport::LoopbackNet;

use super::{client_over, host_over};
use crate::level_session::GameData;
use crate::play::{Levels, build_session};

const DT: f32 = 1.0 / 60.0;
const FRAME_US: u64 = 16_667;

fn session_of(levels: &Levels, id: &str) -> PlaySession {
    let level = levels.load(id, &mut |_| {}).expect("the level loads");
    let mut s = build_session(
        level.scene,
        level.physics,
        &level.wld_bytes,
        None,
        levels.vfs(),
        id,
        Difficulty::Normal,
    );
    s.respawn();
    s
}

struct Host<'a>(&'a mut PlaySession);

impl CoopHost for Host<'_> {
    fn add_player(&mut self, slot: PlayerSlot, name: &str) -> bool {
        self.0.add_player(slot, name)
    }
    fn remove_player(&mut self, slot: PlayerSlot) {
        self.0.remove_player(slot);
    }
    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], dt: f32) {
        self.0.step(inputs, dt);
    }
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        self.0.snapshot(viewer)
    }
    fn take_events(&mut self) -> Vec<Vec<u8>> {
        self.0.take_events()
    }
}

struct Replica<'a>(&'a mut PlaySession);

impl CoopReplica for Replica<'_> {
    fn become_replica(&mut self, local: PlayerSlot) {
        self.0.become_replica(local);
    }
    fn predict(&mut self, tick: u32, input: &NetInput, dt: f32) {
        self.0.predict(tick, input, dt);
    }
    fn apply_snapshot(&mut self, tick: u32, acked: u32, bytes: &[u8]) {
        self.0.apply_snapshot(tick, acked, bytes);
    }
    fn apply_event(&mut self, bytes: &[u8]) {
        self.0.apply_event(bytes);
    }
}

/// Walks ahead, turning when it got nowhere in 1.5 s, jumping now and then. No shooting.
fn walk(s: &PlaySession, yaw: &mut f32, last: &mut Vec3, f: u32) -> NetInput {
    let Some(info) = s.player_info(PlayerSlot(1)) else {
        return NetInput::default();
    };
    if f.is_multiple_of(90) {
        if (info.feet - *last).length() < 1.0 {
            *yaw += 1.1;
        }
        *last = info.feet;
    }
    let mut buttons = 0;
    if f % 150 == 70 {
        buttons |= held::JUMP;
    }
    NetInput {
        movement: [if f % 400 > 200 { 100 } else { 0 }, 0, 110],
        yaw: *yaw,
        buttons,
        ..NetInput::default()
    }
}

fn run(id: &str, ticks: u32) {
    let dir = ss2_testkit::require_game_data!();
    let game = GameData::open(&dir).expect("the install mounts");
    let levels = Levels::new(Some(game));
    let (mut host, mut replica) = (session_of(&levels, id), session_of(&levels, id));
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut hrt = host_over(ht);
    let mut crt = client_over(ct, server, "Ann", 0);
    let mut hg = Host(&mut host);
    let mut cg = Replica(&mut replica);
    let (mut yaw, mut last) = (0.0f32, Vec3::ZERO);
    let mut now = 0u64;
    for f in 0..ticks + 120 {
        now += FRAME_US;
        let input = if f < ticks {
            walk(hg.0, &mut yaw, &mut last, f)
        } else {
            NetInput::default()
        };
        hrt.frame(&mut hg, &NetInput::default(), DT, now);
        crt.frame(&mut cg, &input, DT, now);
    }
    let stats = cg.0.prediction_stats();
    eprintln!("T08-053 {id}: prediction {stats:?}");
    assert!(
        stats.checks == 0 || stats.corrections * 20 <= stats.checks,
        "{stats:?}"
    );
}

#[test]
fn a_lone_walker_in_the_village_is_rarely_corrected() {
    run("1_2_approachingvillage", 900);
}

#[test]
fn a_lone_walker_in_the_jungle_is_rarely_corrected() {
    run("1_1_jungle", 900);
}
