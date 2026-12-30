//! T08-152: does a co-op guest see every enemy that the host has? A host and a guest of a real level, joined over the
//! loopback as in the app; both players walk and shoot at the nearest enemy with a shotgun, a rocket launcher and a pistol in
//! turn. The guest's shots are also made on its own machine at once, as the app does (the prediction of T08-067), and the
//! host judges the same shots with its own roll of the pellets. Each host enemy that is on the host and was sent to the guest
//! is looked at every tick: when the guest has no copy of it, or the copy is hidden, dead or more than 2 m from the host's
//! for longer than half a second, it is reported, with what the guest's own shots did to it.
//!
//! Needs the game data, and `SS2_GUEST_SIGHT=1` (it takes a minute or two). `SS2_GUEST_SIGHT_LEVEL` names the level.

use std::collections::BTreeMap;

use ss2_core::math::Vec3;
use ss2_game::coop::{CoopHost, CoopReplica, NetInput, PlayerSlot, held};
use ss2_game::difficulty::Difficulty;
use ss2_game::play::PlaySession;
use ss2_game::projectile::DamageTarget as _;
use ss2_transport::LoopbackNet;

use super::{client_over, host_over};
use crate::level_session::GameData;
use crate::play::{Levels, build_session};

const DT: f32 = 1.0 / 60.0;
const FRAME_US: u64 = 16_667;
/// A copy that is wrong for longer than this is a finding, seconds.
const GRACE: f32 = 0.5;
/// The weapons the shooters use in turn: the shotgun, the rocket launcher, the pistol.
/// One shot in this many never reaches the host.
const HOST_MISSES_ONE_IN: u32 = 3;
const WEAPONS: [u16; 3] = [2, 6, 12];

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
    s.set_respawn_on_fire(true);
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
    fn set_client_ack(&mut self, slot: u8, send_tick: u32, acked: &[u32]) {
        self.0.set_client_ack(slot, send_tick, acked);
    }
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        self.0.snapshot(viewer)
    }
    fn take_events(&mut self) -> Vec<Vec<u8>> {
        self.0.take_events()
    }
}

struct Guest<'a>(&'a mut PlaySession);

impl CoopReplica for Guest<'_> {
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

/// A scripted player: walks ahead, turns when it has not got anywhere, aims at the nearest living enemy in range and holds fire.
#[derive(Default)]
struct Walker {
    yaw: f32,
    last_check: Vec3,
    strafe: bool,
}

impl Walker {
    fn input(&mut self, s: &PlaySession, slot: PlayerSlot, f: u32, turn: f32) -> NetInput {
        let Some(info) = s.player_info(slot) else {
            return NetInput::default();
        };
        if f.is_multiple_of(90) {
            if (info.feet - self.last_check).length() < 1.0 {
                self.yaw += turn;
            }
            self.last_check = info.feet;
        }
        let mut buttons = 0;
        if f % 150 == 70 {
            buttons |= held::JUMP;
        }
        let (mut pitch, mut yaw) = (0.0, self.yaw);
        let near = s
            .gameplay()
            .alive_puppets()
            .map(|p| p.position - info.feet)
            .filter(|d| d.length() < 30.0)
            .min_by(|a, b| a.length().total_cmp(&b.length()));
        if let Some(d) = near {
            yaw = (-d.x).atan2(-d.z);
            pitch = (d.y / d.length().max(0.1)).clamp(-1.0, 1.0).asin();
            buttons |= held::FIRE;
        }
        NetInput {
            movement: [if self.strafe { 100 } else { 0 }, 0, 110],
            yaw,
            pitch,
            buttons,
            ..NetInput::default()
        }
    }
}

/// What the sweep knows of one host enemy.
#[derive(Default)]
struct Watch {
    /// The guest has had a copy of it that was right.
    seen: bool,
    /// The time since which the copy has been wrong, and how.
    wrong_since: Option<(f32, &'static str)>,
    /// The time of the guest's own shot that killed the copy, if one did.
    killed_locally: Option<f32>,
    /// Said already.
    said: bool,
}

/// How the guest's copy of the host's enemy `p` is wrong, if it is.
fn wrong(guest: &PlaySession, p: &ss2_game::entities::PuppetRuntime) -> Option<&'static str> {
    let Some(local) = guest.gameplay().replica_puppet_id(p.entity) else {
        return Some("no copy at all");
    };
    let Some(copy) = guest.gameplay().puppet(local) else {
        return Some("the copy is hidden or dead");
    };
    (copy.position.distance(p.position) > 2.0).then_some("the copy is more than 2 m away")
}

fn run(id: &str, ticks: u32) {
    let dir = ss2_testkit::require_game_data!();
    let game = GameData::open(&dir).expect("the install mounts");
    let levels = Levels::new(Some(game));
    let vfs = levels.vfs().expect("the install mounts");
    let (mut host, mut guest) = (session_of(&levels, id), session_of(&levels, id));
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut hrt = host_over(ht);
    let mut crt = client_over(ct, server, "Ann", 0);
    let mut hg = Host(&mut host);
    let mut cg = Guest(&mut guest);
    let (mut w0, mut w1) = (
        Walker::default(),
        Walker {
            yaw: 0.5,
            strafe: true,
            ..Walker::default()
        },
    );
    let mut watch: BTreeMap<u64, Watch> = BTreeMap::new();
    let mut killed_here: BTreeMap<ss2_sim::EntityId, f32> = BTreeMap::new();
    let mut findings = Vec::new();
    let (mut shots, mut local_kills, mut now) = (0u32, 0u32, 0u64);
    let (mut guest_hits, mut host_hits, mut host_kills) = (0u32, 0u32, 0u32);
    for f in 0..ticks + 300 {
        now += FRAME_US;
        let time = now as f32 / 1.0e6;
        let live = f < ticks;
        let host_in = if live {
            w0.input(hg.0, PlayerSlot(0), f, 1.3)
        } else {
            NetInput::default()
        };
        let guest_in = if live {
            w1.input(hg.0, PlayerSlot(1), f, -1.1)
        } else {
            NetInput::default()
        };
        hrt.frame(&mut hg, &host_in, DT, now);
        crt.frame(&mut cg, &guest_in, DT, now);
        // The shots: the guest's own at once, and the host's judgement of the same one with its own roll.
        if live && guest_in.buttons & held::FIRE != 0 && f % 6 == 0 {
            let weapon = WEAPONS[(shots as usize) % WEAPONS.len()];
            shots += 1;
            let targets: BTreeMap<_, _> =
                cg.0.gameplay()
                    .alive_puppets()
                    .map(|p| (p.target_id(), p.entity))
                    .collect();
            if let Ok(out) =
                cg.0.fire_weapon_shot_from(weapon, 0.0, 1, None, false, vfs, &mut [])
            {
                guest_hits += out.hitscan.iter().filter(|h| h.target.is_some()).count() as u32;
                for kill in &out.kills {
                    local_kills += 1;
                    if let Some(&local) = targets.get(&kill.victim) {
                        killed_here.insert(local, time);
                    }
                }
            }
            // Every third shot never reaches the host (a lost input, a shot that turns out a miss there): the guest's
            // own hits are then the only ones.
            if shots % HOST_MISSES_ONE_IN != 0 {
                hg.0.with_rewound_world(0, |w| {
                    w.as_seat(PlayerSlot(1), |s| {
                        if let Ok(out) =
                            s.fire_weapon_shot_from(weapon, 0.0, 1, None, false, vfs, &mut [])
                        {
                            host_hits +=
                                out.hitscan.iter().filter(|h| h.target.is_some()).count() as u32;
                            host_kills += out.kills.len() as u32;
                        }
                    })
                });
            }
        }
        if f < 300 {
            continue;
        }
        let near_a_seat = |at: Vec3| {
            [PlayerSlot(0), PlayerSlot(1)]
                .iter()
                .filter_map(|s| hg.0.player_info(*s))
                .any(|i| i.feet.distance(at) < 40.0)
        };
        for p in hg.0.gameplay().alive_puppets() {
            let w = watch.entry(p.entity.to_u64()).or_default();
            match wrong(cg.0, p) {
                None => {
                    w.seen = true;
                    w.wrong_since = None;
                }
                Some(how) => {
                    let since = w.wrong_since.get_or_insert((time, how)).0;
                    let after = if w.seen { GRACE } else { 4.0 };
                    if time - since > after && !w.said && (w.seen || near_a_seat(p.position)) {
                        w.said = true;
                        let local = cg.0.gameplay().replica_local_id(p.entity.to_u64());
                        w.killed_locally = killed_here.get(&local).copied();
                        findings.push(format!(
                            "{id} t={time:.1}s host enemy {} ({:?}) at {:?}: {how} since t={since:.1}s; \
                             {}; the guest's own shot killed its copy at {:?}",
                            p.entity.to_u64(),
                            p.kind,
                            p.position,
                            if w.seen {
                                "was shown before"
                            } else {
                                "never shown"
                            },
                            w.killed_locally,
                        ));
                    }
                }
            }
        }
    }
    eprintln!(
        "T08-152 {id}: {shots} shots of the guest, {guest_hits} pellets hit an enemy on its machine, {local_kills} of its victims died there; \
         the host's judgement of the same shots: {host_hits} pellets, {host_kills} kills; {} enemies watched, {} findings",
        watch.len(),
        findings.len()
    );
    for line in &findings {
        eprintln!("T08-152 finding: {line}");
    }
    assert!(
        findings.is_empty(),
        "{} enemies are not seen",
        findings.len()
    );
}

fn wanted() -> bool {
    std::env::var_os("SS2_GUEST_SIGHT").is_some()
}

#[test]
fn a_guest_sees_every_enemy_in_the_jungle() {
    if !wanted() {
        return;
    }
    let level = std::env::var("SS2_GUEST_SIGHT_LEVEL").unwrap_or_else(|_| "1_1_jungle".into());
    run(&level, 7200);
}

#[test]
fn a_guest_sees_every_enemy_in_the_village() {
    if !wanted() {
        return;
    }
    run("1_2_approachingvillage", 7200);
}
