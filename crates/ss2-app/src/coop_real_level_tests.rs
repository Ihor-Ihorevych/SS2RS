//! Co-op on a real level (T08-050): a host `PlaySession` and a replica `PlaySession` of a campaign level, built the way
//! the app builds them, joined through the real endpoints over the loopback; two scripted players walk and shoot for
//! about a minute of game time, then the replica must agree with the host ([`first_difference`]). Prints the snapshot
//! sizes, the traffic, the time per tick and the prediction's corrections. Needs the game data (skips without it).

use std::cell::RefCell;
use std::time::{Duration, Instant};

use ss2_core::math::Vec3;
use ss2_game::coop::{CoopHost, CoopReplica, NetInput, PlayerSlot, held};
use ss2_game::difficulty::Difficulty;
use ss2_game::play::PlaySession;
use ss2_game::play::coop_debug::first_difference;
use ss2_net::netsim::LinkConfig;
use ss2_transport::{Impaired, LoopbackNet};

use super::{client_over, host_over};
use crate::coop_runtime::ConnState;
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
    s.set_respawn_on_fire(true);
    s.respawn();
    s
}

struct Rec<'a> {
    s: &'a mut PlaySession,
    sizes: RefCell<Vec<usize>>,
    step_time: Duration,
    ticks: u32,
}

impl CoopHost for Rec<'_> {
    fn add_player(&mut self, slot: PlayerSlot, name: &str) -> bool {
        self.s.add_player(slot, name)
    }
    fn remove_player(&mut self, slot: PlayerSlot) {
        self.s.remove_player(slot);
    }
    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], dt: f32) {
        let t = Instant::now();
        self.s.step(inputs, dt);
        self.step_time += t.elapsed();
        self.ticks += 1;
    }
    fn set_client_ack(&mut self, slot: u8, send_tick: u32, acked: &[u32]) {
        self.s.set_client_ack(slot, send_tick, acked);
    }
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        let b = self.s.snapshot(viewer);
        self.sizes.borrow_mut().push(b.len());
        b
    }
    fn take_events(&mut self) -> Vec<Vec<u8>> {
        self.s.take_events()
    }
}

struct RecReplica<'a> {
    s: &'a mut PlaySession,
    apply_time: Duration,
    applied: u32,
}

impl CoopReplica for RecReplica<'_> {
    fn become_replica(&mut self, local: PlayerSlot) {
        self.s.become_replica(local);
    }
    fn predict(&mut self, tick: u32, input: &NetInput, dt: f32) {
        self.s.predict(tick, input, dt);
    }
    fn apply_snapshot(&mut self, tick: u32, acked: u32, bytes: &[u8]) {
        let t = Instant::now();
        self.s.apply_snapshot(tick, acked, bytes);
        self.apply_time += t.elapsed();
        self.applied += 1;
    }
    fn apply_event(&mut self, bytes: &[u8]) {
        self.s.apply_event(bytes);
    }
}

/// A scripted player: walks ahead, turns when it has not got anywhere, shoots at the nearest living enemy in range,
/// jumps now and then.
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
        let mut pitch = 0.0;
        let mut yaw = self.yaw;
        let near = s
            .gameplay()
            .alive_puppets()
            .map(|p| (p.position - info.feet, p.position))
            .filter(|(d, _)| d.length() < 30.0)
            .min_by(|a, b| a.0.length().total_cmp(&b.0.length()));
        if let Some((d, _)) = near {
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

fn stats(v: &[usize]) -> String {
    if v.is_empty() {
        return "none".into();
    }
    let sum: usize = v.iter().sum();
    format!(
        "min {} / mean {} / max {} bytes",
        v.iter().min().unwrap(),
        sum / v.len(),
        v.iter().max().unwrap()
    )
}

fn run_level(id: &str, ticks: u32) {
    let dir = ss2_testkit::require_game_data!();
    let game = GameData::open(&dir).expect("the install mounts");
    let levels = Levels::new(Some(game));
    let (mut host, mut replica) = (session_of(&levels, id), session_of(&levels, id));
    let puppets = host.gameplay().puppet_count();
    let items = host.gameplay().item_count();

    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut hrt = host_over(ht);
    let mut crt = client_over(ct, server, "Ann", 0);

    let mut hg = Rec {
        s: &mut host,
        sizes: RefCell::default(),
        step_time: Duration::ZERO,
        ticks: 0,
    };
    let mut cg = RecReplica {
        s: &mut replica,
        apply_time: Duration::ZERO,
        applied: 0,
    };
    let (mut w0, mut w1) = (
        Walker {
            yaw: 0.0,
            ..Walker::default()
        },
        Walker {
            yaw: 0.5,
            strafe: true,
            ..Walker::default()
        },
    );
    let settle = 300;
    let mut now = 0u64;
    let started = Instant::now();
    let mut max_travel = 0.0f32;
    for f in 0..ticks + settle {
        now += FRAME_US;
        let (host_in, client_in) = if f < ticks {
            (
                w0.input(hg.s, PlayerSlot(0), f, 1.3),
                w1.input(hg.s, PlayerSlot(1), f, -1.1),
            )
        } else {
            (NetInput::default(), NetInput::default())
        };
        let mut host_in = host_in;
        host_in.yaw = if f < ticks { host_in.yaw } else { w0.yaw };
        hrt.frame(&mut hg, &host_in, DT, now);
        crt.frame(&mut cg, &client_in, DT, now);
        if let Some(i) = hg.s.player_info(PlayerSlot(1)) {
            max_travel = max_travel.max(i.feet.length());
        }
    }
    let wall = started.elapsed();
    let seconds = now as f64 / 1e6;
    let host_out = hrt.link().endpoint().stats().bytes_out_total as f64 / seconds;
    let client_out = crt.link().endpoint().stats().bytes_out_total as f64 / seconds;
    assert_eq!(*crt.state(), ConnState::Connected(PlayerSlot(1)));
    let sizes = hg.sizes.borrow().clone();
    let pred = cg.s.prediction_stats();
    eprintln!(
        "T08-050 {id}: {puppets} puppets, {items} items in the level; full snapshots {}; host -> client {:.1} kB/s, client -> host {:.1} kB/s; \
         host step {:.2} ms/tick, apply {:.2} ms/snapshot ({} applied); wall {:.1} s for {:.0} s of game; \
         prediction {pred:?}; the second player got {max_travel:.1} m from the origin",
        stats(&sizes),
        host_out / 1000.0,
        client_out / 1000.0,
        hg.step_time.as_secs_f64() * 1000.0 / f64::from(hg.ticks.max(1)),
        cg.apply_time.as_secs_f64() * 1000.0 / f64::from(cg.applied.max(1)),
        cg.applied,
        wall.as_secs_f64(),
        seconds,
    );
    let difference = first_difference(hg.s, cg.s);
    if let Some(d) = difference {
        panic!("the replica differs from the host on {id}: {d}");
    }
}

#[test]
fn the_replica_matches_the_host_on_the_jungle() {
    run_level("1_1_jungle", 3600);
}

#[test]
fn the_replica_matches_the_host_in_the_village() {
    run_level("1_2_approachingvillage", 1800);
}

/// T09-881: what a co-op guest draws of the host's puppets, frame by frame at `rate` frames a second over `link`: the track of
/// every puppet that was alive and known to the guest (a run of frames, as its place and heading), as the guest has it and as
/// the host has it, for [`crate::level_session::pose_scan`]'s scan.
type Tracks = Vec<Vec<crate::level_session::pose_scan::Sample>>;

fn guest_tracks(
    dir: &std::path::Path,
    id: &str,
    rate: u32,
    link: LinkConfig,
    seconds: f32,
) -> (Tracks, Tracks, Tracks) {
    use crate::level_session::pose_scan::{BonePose, Sample};
    use crate::puppet_glide::Glide;
    use std::collections::BTreeMap;

    let game = GameData::open(dir).expect("the install mounts");
    let levels = Levels::new(Some(game));
    let (mut host, mut replica) = (session_of(&levels, id), session_of(&levels, id));
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut hrt = host_over(Impaired::new(ht, link.clone(), 31));
    let mut crt = client_over(Impaired::new(ct, link, 32), server, "Ann", 0);
    let mut hg = Rec {
        s: &mut host,
        sizes: RefCell::default(),
        step_time: Duration::ZERO,
        ticks: 0,
    };
    let mut cg = RecReplica {
        s: &mut replica,
        apply_time: Duration::ZERO,
        applied: 0,
    };
    let (mut w0, mut w1) = (
        Walker::default(),
        Walker {
            yaw: 0.5,
            strafe: true,
            ..Walker::default()
        },
    );
    let (dt, frame_us) = (1.0 / rate as f32, 1_000_000 / u64::from(rate));
    let mut now = 0u64;
    let (mut guest, mut hosts): (BTreeMap<u64, Vec<Sample>>, BTreeMap<u64, Vec<Sample>>) =
        (BTreeMap::new(), BTreeMap::new());
    let (mut done_guest, mut done_host): (Tracks, Tracks) = (Vec::new(), Vec::new());
    // The host's bodies as the app draws them with gliding between ticks.
    let (mut glided, mut done_glided): (BTreeMap<u64, Vec<Sample>>, Tracks) =
        (BTreeMap::new(), Vec::new());
    let mut glides: BTreeMap<u64, Glide> = BTreeMap::new();
    let sample = |p: &ss2_game::entities::PuppetRuntime, time: f32| {
        let (_, turn, _) = p.model_transform.to_scale_rotation_translation();
        Sample {
            time,
            bones: vec![BonePose {
                place: p.position,
                turn,
            }],
            root: p.position,
            label: format!("{:?}", p.anim),
            clock: 0.0,
            own: Vec::new(),
        }
    };
    let frames = (seconds * rate as f32) as u32 + 300;
    for f in 0..frames {
        now += frame_us;
        let time = now as f32 / 1.0e6;
        let walk = |w: &mut Walker, slot: PlayerSlot, turn: f32, s: &PlaySession| {
            // The walker counts in frames of 60 a second: scale its frame number.
            w.input(s, slot, f * 60 / rate, turn)
        };
        let host_in = walk(&mut w0, PlayerSlot(0), 1.3, hg.s);
        let client_in = walk(&mut w1, PlayerSlot(1), -1.1, hg.s);
        hrt.frame(&mut hg, &host_in, dt, now);
        crt.frame(&mut cg, &client_in, dt, now);
        if let Some(t) = crt.link().render_time_us() {
            cg.s.set_render_time_us(t);
        }
        if f < 300 {
            continue;
        }
        let mut seen = Vec::new();
        for p in hg.s.gameplay().alive_puppets() {
            let Some(local) = cg.s.gameplay().replica_puppet_id(p.entity) else {
                continue;
            };
            let Some(q) = cg.s.gameplay().puppet(local) else {
                continue;
            };
            let key = p.entity.to_u64();
            seen.push(key);
            guest.entry(key).or_default().push(sample(q, time));
            hosts.entry(key).or_default().push(sample(p, time));
            let shown = glides.entry(key).or_default().show(p.model_transform, time);
            let mut s = sample(p, time);
            let (_, turn, place) = shown.to_scale_rotation_translation();
            s.bones = vec![BonePose { place, turn }];
            s.root = place;
            glided.entry(key).or_default().push(s);
        }
        // A puppet that is no longer there ends its track.
        let gone: Vec<u64> = guest
            .keys()
            .filter(|k| !seen.contains(k))
            .copied()
            .collect();
        for k in gone {
            done_guest.extend(guest.remove(&k));
            done_host.extend(hosts.remove(&k));
            done_glided.extend(glided.remove(&k));
            glides.remove(&k);
        }
    }
    done_guest.extend(guest.into_values());
    done_host.extend(hosts.into_values());
    done_glided.extend(glided.into_values());
    (done_guest, done_host, done_glided)
}

/// `SS2_POSES_GUEST=1`: the guest's puppets over a clean and over a bad link, at 60 and 144 frames a second.
#[test]
fn the_guest_scan() {
    use crate::level_session::pose_scan::{What, scan};

    if std::env::var_os("SS2_POSES_GUEST").is_none() {
        return;
    }
    let _gpu = crate::test_frames::gpu_guard();
    let dir = ss2_testkit::require_game_data!();
    let level =
        std::env::var("SS2_POSES_LEVEL").unwrap_or_else(|_| "1_2_approachingvillage".into());
    let bad = LinkConfig {
        latency_us: 50_000,
        jitter_us: 25_000,
        loss_ppm: 30_000,
        reorder_ppm: 20_000,
        reorder_delay_us: 30_000,
        ..LinkConfig::default()
    };
    for (name, link) in [("clean", LinkConfig::default()), ("bad", bad)] {
        for rate in [60_u32, 144] {
            let (guest, host, glided) = guest_tracks(&dir, &level, rate, link.clone(), 25.0);
            let summary = |tracks: &Tracks| {
                let (mut frames, mut jerk, mut hold, mut roothold, mut moving, mut fast) =
                    (0, 0, 0, 0, 0, 0);
                let mut worst = Vec::new();
                for t in tracks.iter().filter(|t| t.len() >= 30) {
                    let way: f32 = t.windows(2).map(|w| w[0].root.distance(w[1].root)).sum();
                    if way < 2.0 {
                        continue;
                    }
                    // Whatever flies faster than any walker is a thing thrown: not what is looked at here.
                    let seconds = t[t.len() - 1].time - t[0].time;
                    if way / seconds.max(1e-3) > 30.0 {
                        fast += 1;
                        continue;
                    }
                    moving += 1;
                    frames += t.len();
                    let finds = scan(t);
                    if finds.len() >= 3 {
                        eprintln!(
                            "GUEST track {name} {rate} frames {} way {way:.1} m at {:.1} m/s: {} finds, the first at {:.3}",
                            t.len(),
                            way / seconds,
                            finds.len(),
                            t[finds[0].frame].time
                        );
                    }
                    for f in finds {
                        match f.what {
                            What::Jerk | What::There => {
                                jerk += 1;
                                worst.push((f.step, t[f.frame].time, t[f.frame].label.clone()));
                            }
                            What::Hold => hold += 1,
                            What::RootHold => roothold += 1,
                            What::Swing => {}
                        }
                    }
                }
                worst.sort_by(|a, b| b.0.total_cmp(&a.0));
                let _ = fast;
                (frames, moving, jerk, hold, roothold, worst)
            };
            let (g, h, w) = (summary(&guest), summary(&host), summary(&glided));
            eprintln!(
                "GUEST {name} {rate} puppets {} frames {}: guest jerk {} hold {} roothold {} | host jerk {} hold {} roothold {} | host gliding jerk {} hold {} roothold {}",
                g.1, g.0, g.2, g.3, g.4, h.2, h.3, h.4, w.2, w.3, w.4
            );
            for (step, time, label) in g.5.iter().take(4) {
                eprintln!("GUEST find {name} {rate} t={time:.3} step {step:.3} m {label}");
            }
            // The worst one, frame by frame: where the guest has the puppet and where the host does.
            if let Some((step, time, _)) = g.5.first() {
                for (guest_track, host_track) in guest.iter().zip(&host) {
                    let Some(at) = (1..guest_track.len()).find(|&i| {
                        (guest_track[i].time - time).abs() < 1e-4
                            && guest_track[i].root.distance(guest_track[i - 1].root) > step * 0.9
                    }) else {
                        continue;
                    };
                    if host_track.len() != guest_track.len() {
                        continue;
                    }
                    let from = at.saturating_sub(10);
                    for i in from..(at + 12).min(guest_track.len()) {
                        let (a, h) = (&guest_track[i], &host_track[i]);
                        eprintln!(
                            "GUEST trace {name} {rate} t={:.3} guest ({:.2} {:.2} {:.2}) host ({:.2} {:.2} {:.2}) apart {:.2} {}",
                            a.time,
                            a.root.x,
                            a.root.y,
                            a.root.z,
                            h.root.x,
                            h.root.y,
                            h.root.z,
                            a.root.distance(h.root),
                            a.label
                        );
                    }
                    break;
                }
            }
        }
    }
}

/// T08-071: the second player walks straight into the nearest living enemy (no shooting) for `ticks` ticks, 117 ms round
/// trip; prints what the prediction had to correct. Not a pass/fail on the count: the owner's real run is the judge.
fn run_into_enemies(id: &str, ticks: u32) {
    let dir = ss2_testkit::require_game_data!();
    let game = GameData::open(&dir).expect("the install mounts");
    let levels = Levels::new(Some(game));
    let (mut host, mut replica) = (session_of(&levels, id), session_of(&levels, id));
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let link = LinkConfig {
        latency_us: 29_000,
        ..LinkConfig::default()
    };
    let mut hrt = host_over(Impaired::new(ht, link.clone(), 31));
    let mut crt = client_over(Impaired::new(ct, link, 32), server, "Ann", 0);
    let mut hg = Rec {
        s: &mut host,
        sizes: RefCell::default(),
        step_time: Duration::ZERO,
        ticks: 0,
    };
    let mut cg = RecReplica {
        s: &mut replica,
        apply_time: Duration::ZERO,
        applied: 0,
    };
    let mut now = 0u64;
    let mut closest = f32::MAX;
    for f in 0..ticks + 120 {
        now += FRAME_US;
        let mut input = NetInput::default();
        if f >= 60
            && let Some(info) = hg.s.player_info(PlayerSlot(1))
        {
            let near =
                hg.s.gameplay()
                    .alive_puppets()
                    .map(|p| p.position - info.feet)
                    .min_by(|a, b| a.length().total_cmp(&b.length()));
            if let Some(d) = near {
                closest = closest.min(d.length());
                input = NetInput {
                    movement: [0, 0, 127],
                    yaw: (-d.x).atan2(-d.z),
                    ..NetInput::default()
                };
            }
        }
        hrt.frame(&mut hg, &NetInput::default(), DT, now);
        crt.frame(&mut cg, &input, DT, now);
    }
    let pred = cg.s.prediction_stats();
    eprintln!(
        "T08-071 {id}: walking into the enemies at 117 ms: {pred:?}; closest enemy {closest:.2} m; {:.1} s of game",
        now as f64 / 1e6
    );
}

#[test]
#[ignore = "about a minute: run it by name when looking at T08-071"]
fn walking_into_the_enemies_of_the_village_at_117_ms() {
    run_into_enemies("1_2_approachingvillage", 1500);
}

/// T09-882, `SS2_POSES_HOST=1`: what a co-op host draws of the world that is not a puppet, frame by frame at 60 and 144 frames
/// a second: the view, the places a mover carries, the doors and the projectiles, as the session has them when the frame is
/// drawn (the host is stepped in ticks of 1/60 s; the view is drawn on by [`PlaySession::set_view_ahead`]). A series that
/// stands for frames and then moves on is stepped by tick. `SS2_POSES_LEVEL` is a list of levels (default the village); every
/// mover is played in a loop from the start, as a script would.
#[test]
fn the_host_scan() {
    use crate::level_session::pose_scan::{BonePose, Sample, What, scan};

    if std::env::var_os("SS2_POSES_HOST").is_none() {
        return;
    }
    let _gpu = crate::test_frames::gpu_guard();
    let dir = ss2_testkit::require_game_data!();
    let levels_wanted =
        std::env::var("SS2_POSES_LEVEL").unwrap_or_else(|_| "1_2_approachingvillage".into());
    let game = GameData::open(&dir).expect("the install mounts");
    let levels = Levels::new(Some(game));
    for id in levels_wanted.split(',') {
        for rate in [60_u32, 144] {
            let mut host = session_of(&levels, id);
            let (ht, _ct) = LoopbackNet::pair();
            let mut hrt = host_over(ht);
            let mut hg = Rec {
                s: &mut host,
                sizes: RefCell::default(),
                step_time: Duration::ZERO,
                ticks: 0,
            };
            let ids: Vec<_> = hg.s.gameplay().movers().map(|(i, _)| i).collect();
            for mover in &ids {
                hg.s.gameplay_mut().mover_play_loop(*mover, 4.0);
            }
            let mut w0 = Walker::default();
            let (dt, frame_us) = (1.0 / rate as f32, 1_000_000 / u64::from(rate));
            let mut now = 0u64;
            let mut views = String::new();
            let single = |p: Vec3, t: f32, label: &str| Sample {
                time: t,
                bones: vec![BonePose {
                    place: p,
                    turn: ss2_core::math::Quat::IDENTITY,
                }],
                root: p,
                label: label.to_string(),
                clock: 0.0,
                own: Vec::new(),
            };
            let parts = hg.s.gameplay().mover_part_count();
            let mut extrapolated = vec![crate::puppet_glide::Ahead::default(); parts];
            let mut drawn_movers: Vec<Vec<Sample>> = vec![Vec::new(); parts];
            let (mut camera, mut doors, mut movers): (
                Vec<Sample>,
                Vec<Vec<Sample>>,
                Vec<Vec<Sample>>,
            ) = (Vec::new(), Vec::new(), vec![Vec::new(); parts]);
            let door_count = hg.s.gameplay().door_count();
            doors.resize(door_count, Vec::new());
            let (mut shot_frames, mut still_shot_frames, mut last_shots) =
                (0usize, 0usize, Vec::new());
            let frames = (25.0 * rate as f32) as u32 + 300;
            for f in 0..frames {
                now += frame_us;
                let time = now as f32 / 1.0e6;
                let mut input = w0.input(hg.s, PlayerSlot(0), f * 60 / rate, 1.3);
                // Every weapon in turn, firing: what flies is looked at.
                input.weapon = 1 + (f * 60 / rate / 180 % 13) as u8;
                input.buttons |= held::FIRE;
                hrt.frame(&mut hg, &input, dt, now);
                hg.s.set_view_ahead(hrt.ahead());
                if f < 300 {
                    continue;
                }
                camera.push(single(
                    hg.s.rendered_camera(16.0 / 9.0).position,
                    time,
                    "view",
                ));
                if let Some(folder) = std::env::var_os("SS2_POSES_HOST_DUMP") {
                    let feet =
                        hg.s.player_info(PlayerSlot(0))
                            .map_or(Vec3::ZERO, |i| i.feet);
                    let at = camera[camera.len() - 1].root;
                    views.push_str(&format!(
                        "{f},{time:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4}\n",
                        at.x,
                        at.y,
                        at.z,
                        feet.x,
                        feet.y,
                        feet.z,
                        hrt.ahead()
                    ));
                    let _ = std::fs::write(
                        std::path::Path::new(&folder).join(format!("view_{id}_{rate}.csv")),
                        &views,
                    );
                }
                for (i, series) in movers.iter_mut().enumerate() {
                    let (_, _, t) =
                        hg.s.gameplay()
                            .mover_part_matrix(i)
                            .to_scale_rotation_translation();
                    series.push(single(t, time, "mover"));
                    // As the app draws it: drawn on from the tick by what the frame is past it.
                    let on = extrapolated[i].show(
                        hg.s.gameplay().mover_part_matrix(i),
                        hrt.tick(),
                        hrt.ahead() * ss2_game::coop::TICK_HZ as f32,
                    );
                    let (_, _, t) = on.to_scale_rotation_translation();
                    drawn_movers[i].push(single(t, time, "mover drawn"));
                }
                for (i, (_, door)) in hg.s.gameplay().doors().enumerate() {
                    doors[i].push(single(
                        Vec3::new(door.openness() * 3.0, 0.0, 0.0),
                        time,
                        "door",
                    ));
                }
                let shots: Vec<[u32; 3]> =
                    hg.s.projectiles()
                        .positions()
                        .map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
                        .collect();
                if !shots.is_empty() {
                    shot_frames += 1;
                    if shots == last_shots {
                        still_shot_frames += 1;
                    }
                }
                last_shots = shots;
            }
            let summary = |name: &str, tracks: &[Vec<Sample>]| {
                let (mut moving, mut hold, mut jerk) = (0, 0, 0);
                for t in tracks {
                    let way: f32 = t.windows(2).map(|w| w[0].root.distance(w[1].root)).sum();
                    if way < 0.5 {
                        continue;
                    }
                    moving += 1;
                    for f in scan(t) {
                        match f.what {
                            What::RootHold | What::Hold => hold += 1,
                            What::Jerk | What::There => jerk += 1,
                            What::Swing => {}
                        }
                    }
                }
                eprintln!(
                    "HOST {id} {rate} {name}: {} tracks, {moving} that move: held {hold} jerk {jerk}",
                    tracks.len()
                );
            };
            summary("view", std::slice::from_ref(&camera));
            summary("movers", &movers);
            summary("movers drawn on", &drawn_movers);
            summary("doors", &doors);
            eprintln!(
                "HOST {id} {rate} projectiles: {shot_frames} frames with some, {still_shot_frames} of them with every one where it was the frame before"
            );
        }
    }
}
