//! Rides, one by one on a flat floor (roadmap T09-872): every ride the campaign places or its spawners bring is made on
//! a flat, open floor with the real files, the player sits in it, and it is driven with the keys one thing at a time, its
//! guns are fired at a wall 10, 50 and 150 metres off, it is hurt and destroyed. What it did is told beside what its
//! file says. It judges little: somebody reads it. How to start it: `docs/SCENARIOS.md`. Needs the game data and does
//! nothing unless asked; what it prints is game content and stays out of the repository.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_sim::Record;
use ss2_sim::wld_records::ParsedWld;
use ss2_vfs::Vfs;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::combat_fx::CombatFx;
use crate::difficulty::Difficulty;
use crate::entities::GameplayWorld;
use crate::every_enemy_tests::{Ground, env, file_name, floor, number, session, stage, text};
use crate::play::{PlayInput, PlaySession};
use crate::projectile::{DamageHit, DamageType};
use crate::rides::{RideGun, RideKind, RideProfile};

const DT: f32 = 1.0 / 60.0;

/// A ride as the levels use it.
struct Kind {
    file: String,
    level: String,
    record: Record,
    profile: Arc<RideProfile>,
    /// How often the levels place it, and in which levels a placed or a spawned one is.
    placed: usize,
    levels: BTreeSet<String>,
    spawned: BTreeSet<String>,
}

/// A wall across the floor `far` metres in front (towards -Z) of the origin.
fn walled(far: f32) -> Arc<LevelScene> {
    let mut scene = floor(Ground::Open);
    let scene = Arc::make_mut(&mut scene);
    let mut block = scene.instances[0];
    block.transform.translation = Vec3::new(0.0, 50.0, -far);
    block.transform.scale = Vec3::new(600.0, 100.0, 1.0);
    scene.instances.push(block);
    Arc::new(scene.clone())
}

fn input(movement: Vec3) -> PlayInput {
    PlayInput {
        movement,
        ..PlayInput::default()
    }
}

/// The ride's place, heading (radians, 0 along -Z) and how far it stands up.
fn pose(s: &PlaySession, ride: ss2_sim::EntityId) -> (Vec3, f32, f32) {
    s.gameplay()
        .puppet(ride)
        .map_or((Vec3::ZERO, 0.0, 1.0), |p| {
            let (_, r, _) = p.model_transform.to_scale_rotation_translation();
            let f = r * Vec3::NEG_Z;
            (p.position, (-f.x).atan2(-f.z), (r * Vec3::Y).y)
        })
}

fn flat(v: Vec3) -> f32 {
    Vec3::new(v.x, 0.0, v.z).length()
}

/// One ride made on `ground` with the player sitting in it; `None` when it cannot be sat in.
fn seated(
    ground: &Arc<LevelScene>,
    world: &GameplayWorld,
    kind: &Kind,
    flies: bool,
) -> Option<(PlaySession, ss2_sim::EntityId)> {
    let mut s = session(ground, world, Difficulty::Normal, 500.0);
    let start = Vec3::new(0.0, if flies { 8.0 } else { 0.05 }, 0.0);
    let ride = s
        .gameplay_mut()
        .stage_one(&kind.record, start, Quat::IDENTITY)?;
    s.update(&PlayInput::default(), DT);
    let seat = s.gameplay().open_seat(ride)?;
    let at = s.gameplay().seat_point(ride, seat)?;
    s.teleport(at - Vec3::Y * 1.0);
    s.set_vitals(100.0, 0.0);
    if !s.enter_ride(ride, seat) {
        return None;
    }
    for _ in 0..180 {
        s.set_vitals(100.0, 0.0);
        s.update(&PlayInput::default(), DT);
    }
    // He looks the way the ride's front points.
    let (at, heading, _) = pose(&s, ride);
    let ahead = Vec3::new(-heading.sin(), 0.0, -heading.cos());
    s.look_at(s.camera().position + ahead * 50.0);
    let _ = at;
    s.riding().map(|_| (s, ride))
}

/// Hold `movement` (and the view `towards`) for `seconds`; every frame's pose.
fn hold(
    s: &mut PlaySession,
    ride: ss2_sim::EntityId,
    movement: Vec3,
    towards: Option<Vec3>,
    seconds: f32,
) -> Vec<(f32, Vec3, f32, f32)> {
    // `towards` is a direction: the view is held along it from where the camera is.
    let mut out = Vec::new();
    let t0 = s.stats().time;
    for _ in 0..(seconds / DT).round() as usize {
        s.set_vitals(100.0, 0.0);
        if let Some(direction) = towards {
            s.look_at(s.camera().position + direction * 80.0);
        }
        s.update(&input(movement), DT);
        let (at, yaw, up) = pose(s, ride);
        out.push((s.stats().time - t0, at, yaw, up));
    }
    out
}

fn motion(run: &[(f32, Vec3, f32, f32)], top: f32) -> String {
    let (Some(first), Some(last)) = (run.first(), run.last()) else {
        return "no frames".into();
    };
    let (mut peak, mut turn_peak, mut tilt) = (0.0_f32, 0.0_f32, 0.0_f32);
    let mut to90 = None;
    for w in run.windows(2) {
        let dt = (w[1].0 - w[0].0).max(1e-4);
        let speed = flat(w[1].1 - w[0].1) / dt;
        peak = peak.max(speed);
        if to90.is_none() && top > 0.0 && speed >= 0.9 * top {
            to90 = Some(w[1].0 - first.0);
        }
        let d = (w[1].2 - w[0].2 + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        turn_peak = turn_peak.max((d / dt).abs());
    }
    for r in run {
        tilt = tilt.max(r.3.clamp(-1.0, 1.0).acos().to_degrees());
    }
    let heights = run.iter().map(|r| r.1.y);
    let (low, high) = (
        heights.clone().fold(f32::MAX, f32::min),
        heights.fold(f32::MIN, f32::max),
    );
    let end = run.len().saturating_sub(6);
    let end_speed = flat(last.1 - run[end].1) / (last.0 - run[end].0).max(1e-4);
    format!(
        "{:.1} m flat, height {:+.2}..{:+.2} (to {:+.2}), peak {peak:.1} m/s{}, end {end_speed:.1} m/s, turned {:+.0} deg (at most {:.0} deg/s), tilt {tilt:.0} deg",
        flat(last.1 - first.1),
        low - first.1.y,
        high - first.1.y,
        last.1.y - first.1.y,
        to90.map_or(String::new(), |t| format!(" (90% after {t:.2} s)")),
        (last.2 - first.2).to_degrees(),
        turn_peak.to_degrees(),
    )
}

/// What the files say of the ride's motion, the numbers the drive is read against.
fn files(kind: &Kind) -> String {
    let p = &kind.profile;
    let gun = |g: &Option<RideGun>| {
        g.as_ref().map_or("none".to_owned(), |g| {
            let blasts: Vec<String> = g
                .blasts
                .iter()
                .map(|b| {
                    format!(
                        "{:?}/{:?} decline {:.0}/{:.0}",
                        b.projectile.map(|c| c.flying_speed),
                        b.bullets.map(|b| b.count),
                        b.aim.decline_heading,
                        b.aim.decline_pitch
                    )
                })
                .collect();
            let period: Vec<String> = g
                .passes
                .iter()
                .map(|p| format!("{:.3}", p.period))
                .collect();
            format!(
                "period {} blasts {} events {}",
                period.join("/"),
                blasts.join(" "),
                g.passes.iter().map(|p| p.events.len()).sum::<usize>()
            )
        })
    };
    let motion = match &p.kind {
        RideKind::Ground(m) => format!(
            "fwd {:.1} back {:.1} side {:.1} accel {:.1} decel {:.1} turn {:.0} deg/s jump {:.1}{}",
            m.forward,
            m.backward,
            m.side,
            m.accel,
            m.decel,
            m.turn.to_degrees(),
            m.jump,
            if m.hover.is_some() { " hover" } else { "" }
        ),
        RideKind::Air(f) => format!("air {f:?}"),
        RideKind::Turret { turn_rate, .. } => format!("turret {:.0} deg/s", turn_rate.to_degrees()),
        RideKind::Other => "other".into(),
    };
    format!(
        "{motion}; gun {}; second {}",
        gun(&p.gun),
        gun(&p.secondary)
    )
}

fn drive(kind: &Kind, world: &GameplayWorld, flies: bool) {
    let open = floor(Ground::Open);
    let Some((mut s, ride)) = seated(&open, world, kind, flies) else {
        eprintln!("  NOT SAT IN");
        return;
    };
    let tag = format!("RIDE drive {}", kind.file);
    let (_, heading, _) = pose(&s, ride);
    let ahead = Vec3::new(-heading.sin(), 0.0, -heading.cos());
    let right = Vec3::new(-ahead.z, 0.0, ahead.x);
    let top = match &kind.profile.kind {
        RideKind::Ground(m) => m.forward,
        RideKind::Air(f) => f.front.top,
        _ => 0.0,
    };
    let fixed = !matches!(kind.profile.kind, RideKind::Ground(_) | RideKind::Air(_));
    if fixed {
        let run = hold(&mut s, ride, Vec3::ZERO, Some(right), 3.0);
        eprintln!(
            "{tag}: view 90 deg to the right, 3 s: {}",
            motion(&run, 0.0)
        );
        let run = hold(&mut s, ride, Vec3::ZERO, Some(-right), 3.0);
        eprintln!(
            "{tag}: view 180 deg back to the left, 3 s: {}",
            motion(&run, 0.0)
        );
        return;
    }
    let run = hold(&mut s, ride, Vec3::ZERO, Some(ahead), 1.0);
    eprintln!("{tag}: rest {}", motion(&run, 0.0));
    let run = hold(&mut s, ride, Vec3::Z, Some(ahead), 5.0);
    eprintln!(
        "{tag}: forward 5 s (file {top:.1} m/s): {}",
        motion(&run, top)
    );
    let run = hold(&mut s, ride, Vec3::ZERO, Some(ahead), 2.5);
    eprintln!("{tag}: let go 2.5 s: {}", motion(&run, 0.0));
    let run = hold(&mut s, ride, Vec3::NEG_Z, Some(ahead), 4.0);
    eprintln!("{tag}: back 4 s: {}", motion(&run, 0.0));
    let run = hold(&mut s, ride, Vec3::NEG_X, Some(ahead), 2.0);
    eprintln!("{tag}: left 2 s: {}", motion(&run, 0.0));
    let run = hold(&mut s, ride, Vec3::X, Some(ahead), 2.0);
    eprintln!("{tag}: right 2 s: {}", motion(&run, 0.0));
    let run = hold(&mut s, ride, Vec3::ZERO, Some(right), 3.0);
    eprintln!(
        "{tag}: view 90 deg to the right, 3 s: {}",
        motion(&run, 0.0)
    );
    let run = hold(&mut s, ride, Vec3::Y, Some(right), 2.0);
    eprintln!("{tag}: up 2 s: {}", motion(&run, 0.0));
    let run = hold(&mut s, ride, Vec3::NEG_Y, Some(right), 2.0);
    eprintln!("{tag}: down 2 s: {}", motion(&run, 0.0));
    let run = hold(&mut s, ride, Vec3::Z, Some(-ahead), 6.0);
    eprintln!(
        "{tag}: forward while the view is turned right round, 6 s: {}",
        motion(&run, top)
    );
}

/// Driven at a wall, full ahead, then let go and backed away.
fn wall(kind: &Kind, world: &GameplayWorld, flies: bool) {
    let scene = walled(40.0);
    let Some((mut s, ride)) = seated(&scene, world, kind, flies) else {
        eprintln!("  NOT SAT IN");
        return;
    };
    let tag = format!("RIDE wall {}", kind.file);
    let (_, heading, _) = pose(&s, ride);
    let ahead = Vec3::new(-heading.sin(), 0.0, -heading.cos());
    let every = number("SS2_RIDES_TRACE", 0.0) as usize;
    for (what, movement, seconds) in [
        ("full ahead", Vec3::Z, 5.0),
        ("let go", Vec3::ZERO, 3.0),
        ("back", Vec3::NEG_Z, 3.0),
    ] {
        let run = hold(&mut s, ride, movement, Some(ahead), seconds);
        eprintln!(
            "{tag}: {what} {seconds} s: {}; {}",
            motion(&run, 0.0),
            state(&s, ride)
        );
        if every > 0 {
            for r in run.iter().step_by(every) {
                eprintln!(
                    "    t {:.2} at {:.2} up {:.2} (tilt {:.0} deg)",
                    r.0,
                    r.1,
                    r.3,
                    r.3.clamp(-1.0, 1.0).acos().to_degrees()
                );
            }
        }
    }
}

/// The guns, fired at a wall.
fn guns(kind: &Kind, world: &GameplayWorld, flies: bool, metres: &[f32], seconds: f32) {
    for &far in metres {
        let wall = walled(far);
        let Some((mut s, ride)) = seated(&wall, world, kind, flies) else {
            eprintln!("  NOT SAT IN");
            return;
        };
        let tag = format!("RIDE gun {} at {far:.0} m", kind.file);
        for (slot, gun) in [&kind.profile.gun, &kind.profile.secondary]
            .into_iter()
            .enumerate()
        {
            if gun.is_none() {
                continue;
            }
            let (_, heading, _) = pose(&s, ride);
            let ahead = Vec3::new(-heading.sin(), 0.0, -heading.cos());
            // The view is level, along the ride's heading. The crosshair is the middle of the view
            // the game draws and aims from (the camera behind the craft), not of the rider's eye.
            let eye = s.camera().position;
            let look = eye + ahead * 80.0;
            for _ in 0..30 {
                s.look_at(look);
                s.update(&input(Vec3::ZERO), DT);
            }
            let camera = s.rendered_camera(16.0 / 9.0);
            let f = camera.forward();
            let wall = -far + 0.5;
            let reach = (wall - camera.position.z) / f.z.min(-1e-3);
            let looked = camera.position + f * reach;
            let before = s.gameplay().ride_ammo(ride, slot);
            let _ = s.take_combat_fx();
            let mut impacts: Vec<Vec3> = Vec::new();
            let mut bursts = 0;
            let mut trail_starts: Vec<Vec3> = Vec::new();
            let ticks = (seconds / DT) as usize;
            for tick in 0..ticks {
                s.set_vitals(100.0, 0.0);
                s.look_at(look);
                let mut i = input(Vec3::ZERO);
                if slot == 0 {
                    i.fire = true;
                } else {
                    i.alt_fire = true;
                }
                s.update(&i, DT);
                for fx in s.take_combat_fx() {
                    match fx {
                        CombatFx::Impact(i) => impacts.push(i.point),
                        CombatFx::Burst(b) => {
                            bursts += 1;
                            // Where it was flying to, at the wall's face.
                            let along = (wall - b.position.z) / b.direction.z.min(-1e-3);
                            impacts.push(b.position + b.direction * along.max(0.0));
                        }
                        CombatFx::Trail(t) => trail_starts.push(t.start),
                        _ => {}
                    }
                }
                let _ = tick;
            }
            let after = s.gameplay().ride_ammo(ride, slot);
            let spread = |of: &dyn Fn(&Vec3) -> f32| {
                let n = impacts.len().max(1) as f32;
                let mean = impacts.iter().map(of).sum::<f32>() / n;
                let off = impacts
                    .iter()
                    .map(|p| (of(p) - mean).abs())
                    .fold(0.0, f32::max);
                (mean, off)
            };
            let (mx, ox) = spread(&|p| p.x);
            let (my, oy) = spread(&|p| p.y);
            let (mz, _) = spread(&|p| p.z);
            eprintln!(
                "{tag}: gun {slot}: {} impacts ({bursts} bursts) in {seconds:.0} s = {:.1}/s, ammo {before:?} -> {after:?}, mean at x {mx:+.2} y {my:+.2} z {mz:+.1} (crosshair x {:+.2} y {:+.2}), scatter x {ox:.2} y {oy:.2}, muzzle first at {:?}",
                impacts.len(),
                impacts.len() as f32 / seconds,
                looked.x,
                looked.y,
                trail_starts.first().map(|p| (p.x, p.y, p.z)),
            );
        }
    }
}

/// Hurt, destroyed.
fn ends(kind: &Kind, world: &GameplayWorld, flies: bool) {
    let open = floor(Ground::Open);
    let tag = format!("RIDE end {}", kind.file);
    for share in [0.5_f32, 2.0] {
        let Some((mut s, ride)) = seated(&open, world, kind, flies) else {
            eprintln!("  NOT SAT IN");
            return;
        };
        let max = s.gameplay().puppet(ride).map_or(0.0, |p| p.max_health);
        let hurt = |s: &mut PlaySession, amount: f32| {
            let at = s.gameplay().puppet(ride).map_or(Vec3::ZERO, |p| p.position);
            s.gameplay_mut().damage_ride(
                ride,
                DamageHit {
                    impulse: None,
                    amount,
                    damage_type: DamageType::Piercing,
                    dealer: crate::play::PLAYER_TARGET,
                    direction: Vec3::NEG_Z,
                    point: at,
                },
            )
        };
        let destroyed = hurt(&mut s, max * share);
        let health = s.gameplay().puppet(ride).map(|p| (p.health, p.alive));
        let player = s.health();
        let mut after = Vec::new();
        for second in 1..=6 {
            let before = s.deaths();
            for _ in 0..60 {
                s.update(&PlayInput::default(), DT);
            }
            after.push(format!(
                "{second}s: riding {} health {:.0} deaths {} feet {:.1}",
                s.riding().is_some(),
                s.health(),
                s.deaths() - before,
                s.feet()
            ));
        }
        eprintln!(
            "{tag}: hit for {share} of {max}: destroyed {destroyed}, ride {health:?}, player {player:.0}; then {}",
            after.join(" | ")
        );
    }
}

/// What a ride shows of a rider and itself, to tell before from after.
fn state(s: &PlaySession, ride: ss2_sim::EntityId) -> String {
    let puppet = s.gameplay().puppet(ride);
    let speed = puppet.map_or(0.0, |p| flat(p.velocity));
    format!(
        "riding {} at {:.1} speed {speed:.1} ammo {:?}/{:?} ride health {:?} camera {:.1} player {:.0} weapons down {}",
        s.riding().is_some(),
        puppet.map_or(Vec3::ZERO, |p| p.position),
        s.gameplay().ride_ammo(ride, 0),
        s.gameplay().ride_ammo(ride, 1),
        puppet.map(|p| p.health),
        s.camera().position,
        s.health(),
        s.weapons_put_down(),
    )
}

fn use_key() -> PlayInput {
    PlayInput {
        use_object: true,
        ..PlayInput::default()
    }
}

/// The rider dies in the ride: where he is, the camera, the ride free again, back on his feet with the weapon in hand,
/// able to get in again.
fn dies(kind: &Kind, world: &GameplayWorld, flies: bool) {
    let open = floor(Ground::Open);
    let tag = format!("RIDE dies {}", kind.file);
    let Some((mut s, ride)) = seated(&open, world, kind, flies) else {
        eprintln!("{tag}: NOT SAT IN");
        return;
    };
    s.set_respawn_on_fire(true);
    let seat = s
        .gameplay()
        .ride_of(crate::entities::player_entity_id(0))
        .map(|(_, i)| i)
        .unwrap_or(0);
    eprintln!("{tag}: sitting: {}", state(&s, ride));
    s.hurt_by_world(1.0e6);
    for second in 1..=3 {
        for _ in 0..60 {
            s.update(&PlayInput::default(), DT);
        }
        eprintln!(
            "{tag}: {second} s after: {} waiting to respawn {} seat free {} feet {:.1}",
            state(&s, ride),
            s.waiting_to_respawn(),
            s.gameplay().open_seat(ride).is_some(),
            s.feet()
        );
    }
    let fire = PlayInput {
        fire: true,
        ..PlayInput::default()
    };
    for second in 1..=3 {
        for _ in 0..60 {
            s.update(&fire, DT);
        }
        eprintln!(
            "{tag}: fire pressed, {second} s: {} waiting to respawn {} feet {:.1}",
            state(&s, ride),
            s.waiting_to_respawn(),
            s.feet()
        );
        if !s.waiting_to_respawn() {
            break;
        }
    }
    for _ in 0..120 {
        s.update(&PlayInput::default(), DT);
    }
    let again = s.gameplay().open_seat(ride);
    let got_in = again.is_some_and(|open| {
        s.gameplay().seat_point(ride, open).is_some_and(|at| {
            s.teleport(at - Vec3::Y);
            s.enter_ride(ride, open)
        })
    });
    let _ = seat;
    eprintln!(
        "{tag}: respawned: {}; gets in again {got_in}",
        state(&s, ride)
    );
}

/// A save and a load while he sits in it: the same seat, speed, ammunition, health; he drives on and gets out.
fn saves(kind: &Kind, world: &GameplayWorld, flies: bool) {
    let open = floor(Ground::Open);
    let tag = format!("RIDE save {}", kind.file);
    let Some((mut s, ride)) = seated(&open, world, kind, flies) else {
        eprintln!("{tag}: NOT SAT IN");
        return;
    };
    let (_, heading, _) = pose(&s, ride);
    let ahead = Vec3::new(-heading.sin(), 0.0, -heading.cos());
    hold(&mut s, ride, Vec3::Z, Some(ahead), 1.5);
    let firing = PlayInput {
        fire: true,
        alt_fire: true,
        ..PlayInput::default()
    };
    for _ in 0..30 {
        s.set_vitals(100.0, 0.0);
        s.update(&firing, DT);
    }
    let before = state(&s, ride);
    let bytes = match s.save_state() {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("{tag}: SAVE FAILED {e:?}");
            return;
        }
    };
    // Loaded into a level made the way a load makes it: the ride is not staged, the save brings it.
    let mut loaded = session(&open, world, Difficulty::Normal, 500.0);
    if let Err(e) = loaded.load_state(&bytes) {
        eprintln!("{tag}: LOAD FAILED {e:?}");
        return;
    }
    let after = state(&loaded, ride);
    eprintln!(
        "{tag}: before {before}\n{tag}: after  {after}\n{tag}: {}",
        if before == after { "same" } else { "DIFFERENT" }
    );
    // The next tenth of a second with nothing held, in the game that was saved and in the loaded one: the speed it had
    // is the speed it goes on with.
    for (name, game) in [("saved", &mut s), ("loaded", &mut loaded)] {
        hold(game, ride, Vec3::ZERO, Some(ahead), 0.1);
        eprintln!("{tag}: 0.1 s on, {name}: {}", state(game, ride));
    }
    let run = hold(&mut loaded, ride, Vec3::Z, Some(ahead), 2.0);
    eprintln!("{tag}: driven on 2 s: {}", motion(&run, 0.0));
    for _ in 0..30 {
        loaded.update(&PlayInput::default(), DT);
    }
    loaded.update(&use_key(), DT);
    for _ in 0..120 {
        loaded.update(&PlayInput::default(), DT);
    }
    eprintln!(
        "{tag}: use pressed: riding {} weapons down {} feet {:.1}",
        loaded.riding().is_some(),
        loaded.weapons_put_down(),
        loaded.feet()
    );
}

/// Hand the host's world to the replica.
fn tell(
    host: &mut PlaySession,
    client: &mut PlaySession,
    tick: u32,
    slot: crate::coop::PlayerSlot,
) {
    use crate::play::coop_replication::{apply_snapshot, encode_snapshot};
    apply_snapshot(client, tick, tick, &encode_snapshot(host, slot));
}

/// A second player (a guest on the host, a replica on his own machine): gets in, sees it move, steers, shoots, gets
/// out; and the seat already taken.
fn guest(kind: &Kind, world: &GameplayWorld, flies: bool) {
    use crate::coop::{CoopReplica, NetInput, PlayerSlot, held, pressed};
    let open = walled(25.0);
    let tag = format!("RIDE guest {}", kind.file);
    let slot = PlayerSlot(1);
    let start = Vec3::new(0.0, if flies { 8.0 } else { 0.05 }, 0.0);
    let make = || {
        let mut s = session(&open, world, Difficulty::Normal, 500.0);
        let ride = s
            .gameplay_mut()
            .stage_one(&kind.record, start, Quat::IDENTITY);
        s.update(&PlayInput::default(), DT);
        (s, ride)
    };
    let ((mut host, ride), (mut client, own)) = (make(), make());
    let (Some(ride), Some(own)) = (ride, own) else {
        eprintln!("{tag}: NOT MADE");
        return;
    };
    client.become_replica(slot);
    host.seat_player(slot, "Second");
    let Some(seat) = host.gameplay().open_seat(ride) else {
        eprintln!("{tag}: NO OPEN SEAT");
        return;
    };
    let at = host.gameplay().seat_point(ride, seat).unwrap_or(start);
    let got_in = host
        .as_seat(slot, |s| {
            s.teleport(at - Vec3::Y);
            s.enter_ride(ride, seat)
        })
        .unwrap_or(false);
    host.step_seats(&[(slot, NetInput::default())], DT);
    tell(&mut host, &mut client, 1, slot);
    eprintln!(
        "{tag}: got in {got_in}; host: guest rides {}; replica: knows he rides {} drawn on seat {}",
        host.seat_rides(slot),
        client.riding() == Some(own),
        client.rider_pose().is_some(),
    );
    // The host's own player cannot take the seat now.
    let taken = host.gameplay().open_seat(ride).is_none()
        || !host.enter_ride(ride, host.gameplay().open_seat(ride).unwrap_or(seat));
    eprintln!("{tag}: the seat is taken for the host's player: {taken}");
    let mut tick = 2;
    let mut run =
        |host: &mut PlaySession, client: &mut PlaySession, input: NetInput, ticks: u32| {
            for _ in 0..ticks {
                client.predict(tick, &input, DT);
                host.step_seats(&[(slot, input)], DT);
                tell(host, client, tick, slot);
                tick += 1;
            }
        };
    let ammo0 = host.gameplay().ride_ammo(ride, 0);
    let _ = host.take_combat_fx();
    run(
        &mut host,
        &mut client,
        NetInput {
            buttons: held::FIRE | held::ALT_FIRE,
            ..NetInput::default()
        },
        60,
    );
    let shots = host.take_combat_fx().len();
    eprintln!(
        "{tag}: fired 1 s: {shots} effects on the host, host ammo {ammo0:?} -> {:?}/{:?}, replica's {:?}/{:?}",
        host.gameplay().ride_ammo(ride, 0),
        host.gameplay().ride_ammo(ride, 1),
        client.gameplay().ride_ammo(own, 0),
        client.gameplay().ride_ammo(own, 1)
    );
    let from = host
        .gameplay()
        .puppet(ride)
        .map_or(Vec3::ZERO, |p| p.position);
    run(
        &mut host,
        &mut client,
        NetInput {
            movement: [0, 0, 127],
            ..NetInput::default()
        },
        120,
    );
    let there = host
        .gameplay()
        .puppet(ride)
        .map_or(Vec3::ZERO, |p| p.position);
    let here = client
        .gameplay()
        .puppet(own)
        .map_or(Vec3::ZERO, |p| p.position);
    eprintln!(
        "{tag}: steered 2 s: host's ride moved {:.1} m, replica's ride {:.1} m from it; replica's eye {:.1} from the ride",
        (there - from).length(),
        (there - here).length(),
        client.camera().position.distance(here)
    );
    // The view turned a quarter turn to the right: the craft's heading (or a turret's gun) follows.
    let heading = |s: &PlaySession, id| pose(s, id).1.to_degrees();
    let (host_was, client_was) = (heading(&host, ride), heading(&client, own));
    run(
        &mut host,
        &mut client,
        NetInput {
            yaw: -1.5,
            ..NetInput::default()
        },
        90,
    );
    eprintln!(
        "{tag}: view turned 86 deg right: host's ride turned {:+.0} deg, replica's {:+.0} deg",
        heading(&host, ride) - host_was,
        heading(&client, own) - client_was
    );
    run(&mut host, &mut client, NetInput::default(), 30);
    run(
        &mut host,
        &mut client,
        NetInput {
            pressed: pressed::USE,
            ..NetInput::default()
        },
        1,
    );
    run(&mut host, &mut client, NetInput::default(), 120);
    eprintln!(
        "{tag}: use pressed: host: guest rides {} (seat free {}); replica: riding {} weapons down {}",
        host.seat_rides(slot),
        host.gameplay().open_seat(ride).is_some(),
        client.riding().is_some(),
        client.weapons_put_down()
    );
}

/// A camera scene begins while he sits in it and ends again: he stays seated, nothing hurts him, the ride and the view
/// are his again after.
fn scene(kind: &Kind, world: &GameplayWorld, flies: bool) {
    use ss2_sim::RecordValue;
    let open = floor(Ground::Open);
    let tag = format!("RIDE scene {}", kind.file);
    let Some((mut s, ride)) = seated(&open, world, kind, flies) else {
        eprintln!("{tag}: NOT SAT IN");
        return;
    };
    let record = Record::new(900_001, "SCameraEntity")
        .member(
            "CEntityProperties",
            "4",
            RecordValue::Text("RideCam".into()),
        )
        .member("CEntity", "1", RecordValue::Int(900_001))
        .member(
            "SCameraProperties",
            "1",
            RecordValue::Text("Default".into()),
        );
    let report = s.gameplay_mut().spawn_records(&[record]);
    let Some(Some(cam)) = report.entities.first().map(|e| e.1) else {
        eprintln!("{tag}: NO CAMERA MADE");
        return;
    };
    s.gameplay_mut().set_camera_animations(
        cam,
        vec![ss2_format_ans::Animation {
            name: "Default".into(),
            first_frame: 0,
            last_frame: 300,
            seconds_per_frame: 1.0 / 30.0,
            fps: 30.0,
            translations: Vec::new(),
            rotations: Vec::new(),
            scalars: Vec::new(),
            events: Vec::new(),
        }],
    );
    let (_, heading, _) = pose(&s, ride);
    let ahead = Vec3::new(-heading.sin(), 0.0, -heading.cos());
    hold(&mut s, ride, Vec3::Z, Some(ahead), 1.0);
    eprintln!("{tag}: before: {}", state(&s, ride));
    s.gameplay_mut().play_camera(cam, "Default");
    for second in 1..=3 {
        let run = hold(&mut s, ride, Vec3::Z, Some(ahead), 1.0);
        let hurt = {
            let at = s.gameplay().puppet(ride).map_or(Vec3::ZERO, |p| p.position);
            s.hurt_by_world(50.0);
            let _ = at;
            s.health()
        };
        eprintln!(
            "{tag}: scene {second} s: camera {} {}; hit for 50 -> player {hurt:.0}; {}",
            s.gameplay().current_camera().is_some(),
            motion(&run, 0.0),
            state(&s, ride)
        );
    }
    s.gameplay_mut().camera_user_break(cam);
    for _ in 0..30 {
        s.update(&input(Vec3::ZERO), DT);
    }
    let run = hold(&mut s, ride, Vec3::Z, Some(ahead), 1.0);
    eprintln!(
        "{tag}: after: camera {} {}; {}",
        s.gameplay().current_camera().is_some(),
        motion(&run, 0.0),
        state(&s, ride)
    );
    s.update(&use_key(), DT);
    for _ in 0..120 {
        s.update(&PlayInput::default(), DT);
    }
    eprintln!(
        "{tag}: use pressed: riding {} weapons down {} feet {:.1}",
        s.riding().is_some(),
        s.weapons_put_down(),
        s.feet()
    );
}

/// `SS2_RIDES` names rides (parts of their file names, commas) or `all`; `SS2_RIDES_ONLY` is `list`, `drive`, `guns` or
/// `ends` (several, commas; none: all); `SS2_RIDES_METRES` the wall distances (10,50,150); `SS2_RIDES_SECONDS` how long
/// a gun fires (3).
#[test]
fn every_ride_on_a_flat_floor() {
    let Ok(dir) = ss2_testkit::game_data_dir() else {
        eprintln!("skipped: no game data");
        return;
    };
    let Some(asked) = env("SS2_RIDES") else {
        eprintln!("skipped: SS2_RIDES is not set");
        return;
    };
    let only = env("SS2_RIDES_ONLY").unwrap_or_default();
    let wanted = |what: &str| only.is_empty() || only.split(',').any(|o| o == what);
    let vfs = ss2_vfs::mount_install(&dir).expect("the install mounts");
    let mut kinds: BTreeMap<String, Kind> = BTreeMap::new();
    let mut bytes_of: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut read: BTreeMap<String, Option<Arc<RideProfile>>> = BTreeMap::new();
    for level in ss2_vfs::levels::discover_levels(&vfs).expect("levels") {
        if !level.id.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let bytes = vfs.read(&level.wld).expect("the level reads").to_vec();
        let wld = ParsedWld::parse(&bytes).expect("a world");
        let (world, records) = GameplayWorld::stage(&wld);
        let spawned = world.spawner_template_records();
        let all = records
            .into_iter()
            .map(|r| (r, false))
            .chain(spawned.into_iter().map(|r| (r, true)));
        for (record, from_spawner) in all {
            let Some(params) = text(&record, "en_pppPuppetParams") else {
                continue;
            };
            let profile = read
                .entry(params.clone())
                .or_insert_with(|| {
                    crate::rides::read_ride(&vfs as &dyn Vfs, &params)
                        .filter(|p| {
                            p.seats.iter().any(|s| {
                                s.flags
                                    & (crate::rides::SEAT_WAY_POINT | crate::rides::SEAT_NO_PLAYER)
                                    == 0
                            })
                        })
                        .map(Arc::new)
                })
                .clone();
            let Some(profile) = profile else {
                continue;
            };
            for (rider, behavior, seat) in world.placed_riders(&record) {
                println!(
                    "RIDE pilot {} {} {}: {rider} on {seat:?}, behaviour {behavior:?}",
                    level.id,
                    if from_spawner { "spawner's" } else { "placed" },
                    file_name(&params)
                );
            }
            let name = file_name(&params);
            let kind = kinds.entry(name.clone()).or_insert_with(|| Kind {
                file: name,
                level: level.id.clone(),
                record: record.clone(),
                profile,
                placed: 0,
                levels: BTreeSet::new(),
                spawned: BTreeSet::new(),
            });
            if from_spawner {
                kind.spawned.insert(level.id.clone());
            } else {
                kind.placed += 1;
                kind.levels.insert(level.id.clone());
            }
        }
        bytes_of.insert(level.id.clone(), bytes);
    }
    let chosen: Vec<&Kind> = kinds
        .values()
        .filter(|k| asked == "all" || asked.split(',').any(|a| k.file.contains(a)))
        .collect();
    let metres: Vec<f32> = env("SS2_RIDES_METRES")
        .unwrap_or_else(|| "10,50,150".into())
        .split(',')
        .filter_map(|m| m.parse().ok())
        .collect();
    let seconds = number("SS2_RIDES_SECONDS", 3.0);
    for kind in chosen {
        eprintln!(
            "RIDE {} placed x{} in {:?}, spawned in {:?}; stage of {}\n  files: {}",
            kind.file,
            kind.placed,
            kind.levels,
            kind.spawned,
            kind.level,
            files(kind)
        );
        if [
            "drive", "guns", "ends", "wall", "dies", "saves", "guest", "scene",
        ]
        .iter()
        .all(|w| !wanted(w))
        {
            continue;
        }
        let (world, _) = stage(&vfs, &bytes_of[&kind.level]);
        let flies = matches!(kind.profile.kind, RideKind::Air(_));
        if wanted("drive") {
            drive(kind, &world, flies);
        }
        if wanted("wall") {
            wall(kind, &world, flies);
        }
        if wanted("guns") {
            guns(kind, &world, flies, &metres, seconds);
        }
        if wanted("ends") {
            ends(kind, &world, flies);
        }
        if wanted("dies") {
            dies(kind, &world, flies);
        }
        if wanted("saves") {
            saves(kind, &world, flies);
        }
        if wanted("guest") {
            guest(kind, &world, flies);
        }
        if wanted("scene") {
            scene(kind, &world, flies);
        }
    }
    let _ = build_static;
}
