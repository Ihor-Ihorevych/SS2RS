//! Every ride of the campaign, driven (roadmap T09-872). Each level is loaded as the app does with no window and the
//! rides it places, and those its spawners bring, are listed with what their files say. Then each placed ride is
//! got into by the use key from the places round it, looked at (the camera, the seat), and driven with the keys one
//! thing at a time (full ahead, back, turns, up and down, into a wall, off a ledge), fired, hurt, got out of. What
//! it did is told beside what the ride's file says. It judges nothing: somebody reads it. How to start it:
//! `docs/SCENARIOS.md`. Needs the game data; what it prints is game content and stays out of the repository.

use super::answers::{level_filter, places_round};
use super::*;
use ss2_game::rides::{RideKind, RideProfile};
use ss2_physics::query::{Shape, SpatialQuery};
use std::collections::{BTreeMap, BTreeSet};

/// What `SS2_RIDES_*` asked for.
struct Asked {
    /// Parts of the rides' parameter file names; none: every ride.
    only: Vec<String>,
    /// Which of the phases to run (`list`, `offer`, `drive`, `gun`, `ends`); none: all of them.
    phases: Vec<String>,
    /// Seconds each ride is driven in the level.
    seconds: f32,
    /// Every ride of a kind in a level is driven, not only the first.
    all: bool,
    /// Only the rides of a level with these numbers (its census order); none: every one.
    numbers: Vec<usize>,
}

impl Asked {
    fn wants(&self, phase: &str) -> bool {
        self.phases.is_empty() || self.phases.iter().any(|p| p == phase)
    }

    fn wants_ride(&self, file: &str) -> bool {
        self.only.is_empty()
            || self
                .only
                .iter()
                .any(|o| file.to_lowercase().contains(&o.to_lowercase()))
    }
}

fn file_of(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .trim_end_matches(".ep")
        .to_owned()
}

/// A ride as a level holds it.
struct Placed {
    id: EntityId,
    file: String,
    profile: std::sync::Arc<RideProfile>,
}

/// Whether a player may take any seat of the ride.
fn for_players(profile: &RideProfile) -> bool {
    profile
        .seats
        .iter()
        .any(|s| s.flags & (ss2_game::rides::SEAT_WAY_POINT | ss2_game::rides::SEAT_NO_PLAYER) == 0)
}

fn placed(d: &Driver) -> Vec<Placed> {
    let g = d.session().gameplay();
    g.rides()
        .filter_map(|id| {
            let profile = g.ride_profile(id).filter(|p| for_players(p))?;
            let file = g.puppet(id)?.params_path.clone().unwrap_or_default();
            Some(Placed { id, file, profile })
        })
        .collect()
}

fn kind_word(kind: &RideKind) -> String {
    match kind {
        RideKind::Turret {
            turn_rate,
            accel,
            decel,
        } => format!(
            "turret turn {:.0} deg/s accel {accel:.1} decel {decel:.1}",
            turn_rate.to_degrees()
        ),
        RideKind::Ground(m) => format!(
            "ground fwd {:.1} back {:.1} side {:.1} accel {:.1} decel {:.1} turn {:.0} deg/s{}{}{}",
            m.forward,
            m.backward,
            m.side,
            m.accel,
            m.decel,
            m.turn.to_degrees(),
            if m.hover.is_some() { " hover" } else { "" },
            if m.ball_jump.is_some() { " ball" } else { "" },
            if m.footing.is_some() { " walker" } else { "" },
        ),
        RideKind::Air(f) => format!("air {f:?}"),
        RideKind::Other => "other (not steerable)".to_owned(),
    }
}

fn profile_words(p: &RideProfile) -> String {
    let seats: Vec<String> = p
        .seats
        .iter()
        .map(|s| format!("{}(flags {})", s.name, s.flags))
        .collect();
    let gun = |g: &Option<ss2_game::rides::RideGun>| {
        g.as_ref().map_or("none".to_owned(), |g| {
            let period: Vec<String> = g
                .passes
                .iter()
                .map(|p| format!("{:.2}", p.period))
                .collect();
            format!("{} blasts, period {}", g.blasts.len(), period.join("/"))
        })
    };
    format!(
        "{}; seats {}; gun {}; second gun {}; icon {:?}",
        kind_word(&p.kind),
        seats.join(" "),
        gun(&p.gun),
        gun(&p.secondary),
        p.icon.as_deref().map(file_of)
    )
}

/// The census of a level: rides placed and those its spawners bring.
fn list(level: &str, asked: &Asked) -> usize {
    let d = Driver::start_at(level, None).expect("game data");
    let g = d.session().gameplay();
    let mut count = 0;
    // T08-121: where every vehicle a player can take stands or is made (a gun on its post is not a vehicle here).
    let mut vehicles: Vec<(String, Vec3)> = Vec::new();
    let moves = |p: &RideProfile| matches!(p.kind, RideKind::Ground(_) | RideKind::Air(_));
    for p in placed(&d) {
        if !asked.wants_ride(&p.file) {
            continue;
        }
        count += 1;
        let at = g.entity_position(p.id).unwrap_or_default();
        if moves(&p.profile) {
            vehicles.push((format!("placed {}", p.file), at));
        }
        let puppet = g.puppet(p.id).expect("a puppet");
        eprintln!(
            "RIDES list {level}: placed {} health {}/{} at {at:.1} seat reach {:?}\n  {}",
            super::starts::what(&d, p.id),
            puppet.health,
            puppet.max_health,
            g.open_seat(p.id),
            profile_words(&p.profile)
        );
    }
    // What the spawners bring.
    let dir = ss2_testkit::game_data_dir().expect("game data");
    let game = crate::level_session::GameData::open(&dir).expect("the install mounts");
    let vfs = game.shared_vfs();
    let mut seen = BTreeSet::new();
    for info in g.spawner_infos() {
        let Some(path) = info.template_params else {
            continue;
        };
        if !asked.wants_ride(&path) {
            continue;
        }
        let Some(profile) = ss2_game::rides::read_ride(vfs.as_ref(), &path) else {
            continue;
        };
        if !for_players(&profile) {
            continue;
        }
        if moves(&profile) {
            vehicles.push((format!("spawner {}", file_of(&path)), info.position));
        }
        if seen.insert((path.clone(), info.entity)) {
            count += 1;
            eprintln!(
                "RIDES list {level}: spawner {} makes {} total {} ({:?}) at {:.1}\n  {}",
                g.entity_name(info.entity).unwrap_or("?"),
                path,
                info.total,
                info.kind,
                info.position,
                profile_words(&profile)
            );
        }
    }
    // T08-121: a script that puts a player into a vehicle moves it only if another vehicle overlaps it (1.5 m).
    let mut nearest: Option<(f32, String, String)> = None;
    for (i, a) in vehicles.iter().enumerate() {
        for b in &vehicles[i + 1..] {
            let flat = Vec3::new(a.1.x - b.1.x, 0.0, a.1.z - b.1.z).length();
            if nearest.as_ref().is_none_or(|n| flat < n.0) {
                nearest = Some((flat, a.0.clone(), b.0.clone()));
            }
        }
    }
    eprintln!(
        "RIDES vehicles {level}: {} a player can take; nearest two {}",
        vehicles.len(),
        nearest.map_or("-".to_owned(), |(d, a, b)| format!("{d:.1} m ({a} / {b})"))
    );
    count
}

/// One look at the ride and the player while a key is held.
#[derive(Clone, Copy)]
struct Sample {
    t: f32,
    at: Vec3,
    /// The way the ride's front points, radians (0 along -Z, turning left).
    yaw: f32,
    /// Its up vector's height: 1 stands, 0 on its side.
    up: f32,
    eye: Vec3,
    feet: Vec3,
}

/// The ride and the player, driven.
struct Rig {
    d: Driver,
    ride: EntityId,
    file: String,
    #[allow(dead_code)]
    profile: std::sync::Arc<RideProfile>,
    /// He has got out on purpose: what `hold` measures is his walk, not the ride's.
    on_foot: bool,
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

impl Rig {
    fn ride_at(&self) -> Vec3 {
        self.d
            .session()
            .gameplay()
            .puppet(self.ride)
            .map_or(Vec3::ZERO, |p| p.position)
    }

    fn sample(&self) -> Sample {
        let s = self.d.session();
        let (yaw, up) = s.gameplay().puppet(self.ride).map_or((0.0, 1.0), |p| {
            let (_, rotation, _) = p.model_transform.to_scale_rotation_translation();
            let front = rotation * Vec3::NEG_Z;
            ((-front.x).atan2(-front.z), (rotation * Vec3::Y).y)
        });
        Sample {
            t: self.d.time(),
            at: self.ride_at(),
            yaw,
            up,
            eye: s.camera().position,
            feet: s.feet(),
        }
    }

    /// Where the player stands, whether he sits in the ride, a scene's camera, deaths: what moves a ride away.
    fn what(&self) -> String {
        let s = self.d.session();
        format!(
            "level {:?}, tool says riding {}, session says riding {}, scene camera {}, deaths {}, respawns {}, health {:.0}, feet {:.1}",
            self.d.playing().map(|p| (
                p.name.clone(),
                p.exit_taken,
                p.session.level_exit().map(str::to_owned)
            )),
            self.riding(),
            s.riding().is_some(),
            s.gameplay().current_camera().is_some(),
            s.deaths(),
            s.respawns(),
            s.health(),
            s.feet(),
        )
    }

    fn riding(&self) -> bool {
        self.d.playing().is_some() && self.d.session().riding() == Some(self.ride)
    }

    /// Hold `keys` for `seconds` and tell where the ride was every frame. `look` aims the view first.
    fn hold(&mut self, keys: &[KeyCode], look: Option<Vec3>, seconds: f32) -> Vec<Sample> {
        for &key in keys {
            self.d.key(key, true);
        }
        let end = self.d.time() + seconds;
        let mut out: Vec<Sample> = Vec::new();
        let mut gone = false;
        let mut last_health: Option<f32> = None;
        let trace = std::env::var_os("SS2_RIDES_TRACE").is_some();
        while self.d.time() < end {
            if let Some(direction) = look
                && self.d.playing().is_some()
            {
                // `look` is a direction, held from where the camera is.
                let eye = self.d.session().camera().position;
                self.d.playing_mut().session.look_at(eye + direction * 40.0);
            }
            if !self.d.frame() {
                break;
            }
            if !self.on_foot && !self.riding() {
                // Not the ride's doing to measure further: whoever sits in it was thrown out,
                // killed, or the level moved him (a respawn would read as a runaway).
                eprintln!(
                    "RIDES note: no longer riding at t={:.2}, ride at {:.1}, player health {:?}",
                    self.d.time(),
                    self.ride_at(),
                    self.d.playing().map(|_| self.d.session().health()),
                );
                break;
            }
            let now = self.sample();
            let health = self
                .d
                .session()
                .gameplay()
                .puppet(self.ride)
                .map(|p| p.health);
            if let (Some(before), Some(after)) = (last_health, health)
                && after < before
            {
                eprintln!(
                    "RIDES note: the ride lost {:.0} health at t={:.2} ({after:.0} left) at {:.1}",
                    before - after,
                    now.t,
                    now.at,
                );
            }
            if health.is_some() {
                last_health = health;
            }
            if self.d.session().gameplay().puppet(self.ride).is_none() && !gone {
                gone = true;
                eprintln!(
                    "RIDES note: the ride is gone from the world at t={:.2} (hidden by a script or a patrol: {}; place and alive: {:?}; its health a frame before: {last_health:?}): {}",
                    now.t,
                    self.d.session().gameplay().is_hidden(self.ride),
                    self.d.session().gameplay().puppet_voice_place(self.ride),
                    self.what(),
                );
            }
            if let Some(before) = out.last()
                && (now.at - before.at).length() > 20.0
            {
                // A scene, a respawn or a script moved it: not the craft's own travel.
                eprintln!(
                    "RIDES note: the ride jumped {:.0} m in one frame at t={:.2}, from {:.1} to {:.1}: {}",
                    (now.at - before.at).length(),
                    now.t,
                    before.at,
                    now.at,
                    self.what(),
                );
                break;
            }
            out.push(now);
            if trace && out.len().is_multiple_of(6) {
                let at = self.sample();
                let velocity = self
                    .d
                    .session()
                    .gameplay()
                    .puppet(self.ride)
                    .map_or(Vec3::ZERO, |p| p.velocity);
                let floor = ss2_physics::geometry::Ray::new(at.at + Vec3::Y * 2.0, Vec3::NEG_Y)
                    .and_then(|ray| {
                        self.d
                            .session()
                            .collision_world()
                            .raycast(&ray, 60.0, &level_filter())
                    })
                    .map(|hit| at.at.y - (hit.point.y));
                // What lies ahead (2.5 m) and behind (2.5 m) along the heading: the floor under it, and a wall
                // across the way at knee height.
                let heading = Vec3::new(-at.yaw.sin(), 0.0, -at.yaw.cos());
                let world = self.d.session().collision_world();
                let under = |p: Vec3| {
                    ss2_physics::geometry::Ray::new(p + Vec3::Y * 2.0, Vec3::NEG_Y)
                        .and_then(|ray| world.raycast(&ray, 60.0, &level_filter()))
                        .map(|hit| at.at.y - hit.point.y)
                };
                let (ahead, behind) = (under(at.at + heading * 2.5), under(at.at - heading * 2.5));
                let wall = ss2_physics::geometry::Ray::new(at.at + Vec3::Y * 0.5, heading)
                    .and_then(|ray| world.raycast(&ray, 6.0, &level_filter()))
                    .map(|hit| hit.distance);
                eprintln!("TRACE ahead {ahead:?} behind {behind:?} wall at {wall:?}");
                eprintln!(
                    "TRACE t={:.2} keys {keys:?} at {:.2} yaw {:.0} up {:.2} velocity {:.1} (speed {:.1}) over the floor by {floor:?}",
                    at.t,
                    at.at,
                    at.yaw.to_degrees(),
                    at.up,
                    velocity,
                    velocity.length(),
                );
            }
        }
        if self.d.playing().is_some() {
            for &key in keys {
                self.d.key(key, false);
            }
        }
        out
    }

    fn press_use(&mut self) {
        let key = self.d.use_key();
        self.d.key(key, true);
        self.d.frame();
        self.d.frame();
        if self.d.playing().is_some() {
            self.d.key(key, false);
        }
    }
}

/// What a run of samples shows.
fn motion(samples: &[Sample]) -> String {
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
        return "no frames".into();
    };
    let mut peak = 0.0_f32;
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    let (mut jitter, mut tilt, mut turn_peak) = (0.0_f32, 0.0_f32, 0.0_f32);
    for pair in samples.windows(2) {
        let dt = (pair[1].t - pair[0].t).max(1e-4);
        let speed = flat(pair[1].at - pair[0].at).length() / dt;
        peak = peak.max(speed);
        jitter += (pair[1].at.y - pair[0].at.y).abs();
        let turn = ((pair[1].yaw - pair[0].yaw + std::f32::consts::PI)
            .rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI)
            / dt;
        turn_peak = turn_peak.max(turn.abs());
    }
    for s in samples {
        low = low.min(s.at.y);
        high = high.max(s.at.y);
        tilt = tilt.max(s.up.clamp(-1.0, 1.0).acos().to_degrees());
    }
    let end_speed = if samples.len() > 6 {
        let a = samples[samples.len() - 6];
        flat(last.at - a.at).length() / (last.t - a.t).max(1e-4)
    } else {
        0.0
    };
    format!(
        "{:.1} m ahead flat, {:+.1} m up (height {:.1}..{:.1}), peak {peak:.1} m/s, end {end_speed:.1} m/s, turned {:+.0} deg (at most {:.0} deg/s), tilt {tilt:.0} deg, vertical travel {jitter:.1} m, camera {:.1} m from the ride",
        flat(last.at - first.at).length(),
        last.at.y - first.at.y,
        low - first.at.y,
        high - first.at.y,
        (last.yaw - first.yaw).to_degrees(),
        turn_peak.to_degrees(),
        last.eye.distance(last.at),
    )
}

/// Whether the use key offers the ride from places round its seat, how many of them.
fn offer(level: &str, index: usize, d: &mut Driver, ride: EntityId) {
    let g = d.session().gameplay();
    let Some(seat) = g.open_seat(ride) else {
        let riders = g.riders_of(ride);
        eprintln!(
            "RIDES offer {level} #{index}: no seat a player may take; riders {riders:?} ({}), alive {:?}",
            riders
                .iter()
                .map(|r| g
                    .puppet(*r)
                    .map_or("?".into(), |p| format!("health {:.0}", p.health)))
                .collect::<Vec<_>>()
                .join(", "),
            g.puppet(ride).map(|p| p.alive),
        );
        return;
    };
    let Some(at) = g.seat_point(ride, seat) else {
        return;
    };
    let heading = g.puppet(ride).map_or(0.0, |p| {
        let (_, r, _) = p.model_transform.to_scale_rotation_translation();
        let f = r * Vec3::NEG_Z;
        (-f.x).atan2(-f.z)
    });
    let below = ss2_physics::geometry::Ray::new(at, Vec3::NEG_Y).and_then(|ray| {
        d.session()
            .collision_world()
            .raycast(&ray, 400.0, &level_filter())
            .map(|hit| hit.distance)
    });
    eprintln!(
        "RIDES offer {level} #{index}: floor below the seat {below:?} m (None: no floor within 400 m)"
    );
    let mut report = Vec::new();
    for far in [1.5_f32, 3.0, 5.0, 7.0] {
        let places = places_round(d.session().collision_world(), at, &[far]);
        let (mut yes, mut sides) = (0, [0usize; 4]);
        let mut tries = [0usize; 4];
        for feet in &places {
            d.teleport(*feet);
            d.playing_mut().session.look_at(at);
            d.frame();
            d.playing_mut().session.look_at(at);
            let side = {
                let to = *feet - at;
                let bearing = (-to.x).atan2(-to.z) - heading;
                (bearing.rem_euclid(std::f32::consts::TAU) / std::f32::consts::FRAC_PI_2 + 0.5)
                    as usize
                    % 4
            };
            tries[side] += 1;
            if d.session().ride_to_enter() == Some(ride) {
                yes += 1;
                sides[side] += 1;
            }
        }
        report.push(format!(
            "{far} m: {yes}/{} (front {}/{} left {}/{} back {}/{} right {}/{})",
            places.len(),
            sides[0],
            tries[0],
            sides[1],
            tries[1],
            sides[2],
            tries[2],
            sides[3],
            tries[3]
        ));
    }
    eprintln!(
        "RIDES offer {level} #{index}: use offered {}",
        report.join("; ")
    );
    if report.iter().all(|r| r.contains(": 0/0")) {
        // Nowhere to stand: maybe water to swim in. Feet 1.5 m under the seat, 2 and 4 m round it.
        let mut offered = 0;
        let mut tried = 0;
        for far in [2.0_f32, 4.0] {
            for k in 0..8 {
                let angle = k as f32 * std::f32::consts::FRAC_PI_4;
                let feet = at + Vec3::new(angle.cos() * far, -1.5, angle.sin() * far);
                d.teleport(feet);
                d.playing_mut().session.look_at(at);
                d.frame();
                d.playing_mut().session.look_at(at);
                tried += 1;
                if d.session().ride_to_enter() == Some(ride) {
                    offered += 1;
                }
            }
        }
        eprintln!(
            "RIDES offer {level} #{index}: nowhere to stand; from 16 places in the air or water 1.5 m under the seat: {offered}/{tried} offered; feet there {:.1}, grounded {}",
            d.session().feet(),
            d.session().grounded()
        );
    }
}

/// Get in by the use key from the nearest place that offers the ride.
fn board(rig: &mut Rig) -> Result<String, String> {
    let g = rig.d.session().gameplay();
    let seat = g.open_seat(rig.ride).ok_or("no seat a player may take")?;
    let at = g.seat_point(rig.ride, seat).ok_or("no seat")?;
    for feet in places_round(
        rig.d.session().collision_world(),
        at,
        &[2.0, 3.0, 1.2, 4.0, 6.0],
    ) {
        rig.d.teleport(feet);
        rig.d.playing_mut().session.look_at(at);
        rig.d.frame();
        rig.d.playing_mut().session.look_at(at);
        if rig.d.session().ride_to_enter() != Some(rig.ride) {
            continue;
        }
        rig.press_use();
        let end = rig.d.time() + 4.0;
        while rig.d.time() < end && rig.d.frame() {
            if rig.riding() {
                break;
            }
        }
        if rig.riding() {
            let sat_after = rig.d.time();
            // The climb in plays out.
            rig.d.wait(2.0);
            return Ok(format!(
                "from {:.1} m ({:.1} m up), sat down at {sat_after:.1}",
                feet.distance(at),
                at.y - feet.y
            ));
        }
    }
    Err(format!("no place offered it, seat at {at:.1}"))
}

/// Whether the shape standing at `c` holds the point `p`.
fn holds(shape: &Shape, c: Vec3, p: Vec3) -> bool {
    let d = p - c;
    match shape {
        Shape::Sphere { radius } => d.length() <= *radius,
        Shape::Capsule {
            half_height,
            radius,
        } => {
            let y = d.y.clamp(-*half_height, *half_height);
            (d - Vec3::Y * y).length() <= *radius
        }
        Shape::Box { half_extents } => d.abs().cmple(*half_extents).all(),
        Shape::TurnedBox {
            half_extents,
            rotation,
        } => (rotation.inverse() * d).abs().cmple(*half_extents).all(),
        _ => false,
    }
}

fn seat_and_camera(level: &str, index: usize, rig: &Rig) {
    let s = rig.d.session();
    let g = s.gameplay();
    let eye = s.camera().position;
    let ride = rig.ride_at();
    let seat = g
        .ride_of(ss2_game::entities::player_entity_id(0))
        .and_then(|(r, i)| g.seat_point(r, i))
        .unwrap_or(ride);
    let world = s.collision_world();
    let line = eye - seat;
    let blocked = ss2_physics::geometry::Ray::new(seat, line)
        .and_then(|ray| world.raycast(&ray, line.length(), &level_filter()))
        .map(|hit| hit.distance);
    let inside = g.puppet(rig.ride).map(|p| {
        p.hit_volumes()
            .iter()
            .filter(|(c, shape)| holds(shape, *c, eye))
            .count()
    });
    eprintln!(
        "RIDES camera {level} #{index}: eye {eye:.1}, seat {seat:.1} ({:.1} m from the camera), ride {ride:.1}, wall between seat and camera {blocked:?}, camera inside {inside:?} of its hit volumes, feet {:.1}, weapons put down {}",
        eye.distance(seat),
        s.feet(),
        s.weapons_put_down()
    );
}

/// Drive `rig` in its level.
fn drive(level: &str, index: usize, rig: &mut Rig, asked: &Asked) {
    let tag = format!("RIDES drive {level} #{index} {}", file_of(&rig.file));
    let start = rig.sample();
    let ahead = Vec3::new(-start.yaw.sin(), 0.0, -start.yaw.cos());
    let right = Vec3::new(-ahead.z, 0.0, ahead.x);
    let moves = !matches!(rig.profile.kind, RideKind::Turret { .. } | RideKind::Other);
    if !moves {
        let run = rig.hold(&[], Some(right), 3.0);
        eprintln!("{tag}: view 90 deg to the right, 3 s: {}", motion(&run));
        let run = rig.hold(&[], Some(ahead), 3.0);
        eprintln!("{tag}: view back 90 deg to the left, 3 s: {}", motion(&run));
        return;
    }
    let run = rig.hold(&[], Some(ahead), 1.0);
    eprintln!("{tag}: rest 1 s: {}", motion(&run));
    let run = rig.hold(&[KeyCode::W], Some(ahead), 4.0);
    eprintln!("{tag}: W 4 s: {}", motion(&run));
    let run = rig.hold(&[], Some(ahead), 2.0);
    eprintln!("{tag}: let go 2 s: {}", motion(&run));
    let run = rig.hold(&[KeyCode::S], Some(ahead), 3.0);
    eprintln!("{tag}: S 3 s: {}", motion(&run));
    let run = rig.hold(&[KeyCode::A], Some(ahead), 2.0);
    eprintln!("{tag}: A 2 s: {}", motion(&run));
    let run = rig.hold(&[KeyCode::D], Some(ahead), 2.0);
    eprintln!("{tag}: D 2 s: {}", motion(&run));
    let run = rig.hold(&[], Some(right), 3.0);
    eprintln!("{tag}: view 90 deg to the right, 3 s: {}", motion(&run));
    let run = rig.hold(&[KeyCode::Space], Some(right), 2.0);
    eprintln!("{tag}: Space 2 s: {}", motion(&run));
    let run = rig.hold(&[KeyCode::ControlLeft], Some(right), 2.0);
    eprintln!("{tag}: Ctrl 2 s: {}", motion(&run));
    let on = rig.hold(&[KeyCode::W], Some(right), asked.seconds);
    eprintln!("{tag}: W {} s on: {}", asked.seconds, motion(&on));
    let here = rig.sample();
    eprintln!(
        "{tag}: ends at {:.1}, still riding {}, health {:?}",
        here.at,
        rig.riding(),
        rig.d
            .session()
            .gameplay()
            .puppet(rig.ride)
            .map(|p| (p.health, p.max_health))
    );
}

/// Get out of `rig`'s ride and tell what he is.
fn get_out(level: &str, index: usize, rig: &mut Rig) {
    if !rig.riding() {
        eprintln!("RIDES out {level} #{index}: not riding any more");
        return;
    }
    let ride = rig.ride_at();
    rig.on_foot = true;
    rig.press_use();
    let end = rig.d.time() + 4.0;
    while rig.d.time() < end && rig.d.frame() {
        if !rig.riding() {
            break;
        }
    }
    rig.d.wait(1.0);
    if rig.d.playing().is_none() {
        return;
    }
    let s = rig.d.session();
    let weapons_back = !s.weapons_put_down();
    let feet = s.feet();
    let free = rig.sample();
    // Free to walk off: the best of four ways, away from the ride and the three others.
    let away = flat(feet - ride).normalize_or_zero();
    let away = if away == Vec3::ZERO { Vec3::Z } else { away };
    let mut ways = Vec::new();
    for turn in [0.0_f32, 1.0, -1.0, 2.0] {
        let way = Vec3::new(
            away.x * (turn * std::f32::consts::FRAC_PI_2).cos()
                - away.z * (turn * std::f32::consts::FRAC_PI_2).sin(),
            0.0,
            away.x * (turn * std::f32::consts::FRAC_PI_2).sin()
                + away.z * (turn * std::f32::consts::FRAC_PI_2).cos(),
        );
        let at = rig.sample();
        let walked = rig.hold(&[KeyCode::W], Some(way), 1.0);
        let moved = walked
            .last()
            .map_or(0.0, |l| flat(l.feet - at.feet).length());
        ways.push(format!("{moved:.1}"));
    }
    let _ = free;
    eprintln!(
        "RIDES out {level} #{index}: riding {}, feet {feet:.1} ({:.1} m from the ride, {:+.1} m of height), weapons back {weapons_back}, walks in 1 s (away, left, right, towards) {} m",
        rig.riding(),
        flat(feet - ride).length(),
        feet.y - ride.y,
        ways.join(" "),
    );
}

/// A ride to try: one the level places, or what a spawner of it makes.
enum Source {
    Placed(EntityId),
    Spawner(EntityId, String, String),
}

fn rides_of_level(level: &str, asked: &Asked) {
    let dir = ss2_testkit::game_data_dir().expect("game data");
    let game = crate::level_session::GameData::open(&dir).expect("the install mounts");
    let vfs = game.shared_vfs();
    let mut d = Driver::start_at(level, None).expect("game data");
    d.refill_to_the_most();
    d.wait(1.0);
    let mut sources: Vec<Source> = Vec::new();
    for p in placed(&d) {
        if asked.wants_ride(&p.file) {
            sources.push(Source::Placed(p.id));
        }
    }
    let mut spawners = d.session().gameplay().spawner_infos();
    spawners.sort_by_key(|i| i.entity);
    for info in spawners {
        if let Some(path) = info.template_params
            && asked.wants_ride(&path)
            && ss2_game::rides::read_ride(vfs.as_ref(), &path).is_some_and(|p| for_players(&p))
        {
            let state = format!(
                "made {} of {} already, killed {}, {:?}",
                info.spawned, info.total, info.killed, info.kind
            );
            sources.push(Source::Spawner(info.entity, path, state));
        }
    }
    let mut tried: BTreeMap<String, usize> = BTreeMap::new();
    for (index, source) in sources.into_iter().enumerate() {
        if !asked.numbers.is_empty() && !asked.numbers.contains(&index) {
            continue;
        }
        let (ride, how) = match source {
            Source::Placed(id) => (Some(id), "placed".to_owned()),
            Source::Spawner(spawner, path, state) => {
                let before: BTreeSet<EntityId> = d.session().gameplay().rides().collect();
                let mut made = d
                    .playing_mut()
                    .session
                    .gameplay_mut()
                    .trigger_spawner_spawn_one(spawner);
                // A spawn effect may play first: the ride then comes some moments later.
                let started = d.time();
                while made.is_none() && d.time() < started + 8.0 && d.frame() {
                    made = d
                        .session()
                        .gameplay()
                        .rides()
                        .find(|id| !before.contains(id));
                }
                d.wait(0.5);
                let name = d.session().gameplay().entity_name(spawner).unwrap_or("?");
                let late = if made.is_some() && d.time() > started + 1.0 {
                    format!(" after {:.1} s", d.time() - started)
                } else {
                    String::new()
                };
                (
                    made,
                    format!("spawned by {name}{late} ({}; {state})", file_of(&path)),
                )
            }
        };
        let Some(ride) = ride else {
            eprintln!("RIDES ==== {level} #{index} {how}: NOTHING MADE");
            continue;
        };
        let Some(profile) = d.session().gameplay().ride_profile(ride) else {
            eprintln!("RIDES ==== {level} #{index} {how}: no ride");
            continue;
        };
        let file = d
            .session()
            .gameplay()
            .puppet(ride)
            .and_then(|p| p.params_path.clone())
            .unwrap_or_default();
        let seen = tried.entry(file.clone()).or_default();
        *seen += 1;
        let first = *seen == 1;
        let mut rig = Rig {
            d,
            ride,
            file,
            profile,
            on_foot: false,
        };
        eprintln!(
            "RIDES ==== {level} #{index} {how}: {}",
            super::starts::what(&rig.d, rig.ride)
        );
        if asked.wants("offer") {
            offer(level, index, &mut rig.d, rig.ride);
        }
        if asked.wants("drive") || asked.wants("ends") {
            match board(&mut rig) {
                Ok(how) => {
                    eprintln!("RIDES board {level} #{index}: {how}");
                    seat_and_camera(level, index, &rig);
                    if asked.wants("drive") && (first || asked.all) {
                        drive(level, index, &mut rig, asked);
                    }
                    if asked.wants("ends") {
                        get_out(level, index, &mut rig);
                    }
                }
                Err(why) => eprintln!("RIDES board {level} #{index}: NOT BOARDED, {why}"),
            }
        }
        d = rig.d;
        if d.playing().is_none() {
            eprintln!("RIDES {level}: the level is gone");
            return;
        }
        // The next ride is not looked at from this one's seat.
        if d.session().riding().is_some() {
            d.playing_mut().session.look_at(Vec3::ZERO);
        }
    }
}

/// `SS2_RIDES_LEVEL` names levels (commas) or `all`; `SS2_RIDES_PART=i/n` takes every n-th of them;
/// `SS2_RIDES_ONLY` parts of the rides' file names; `SS2_RIDES_PHASES` any of `list`, `offer`, `drive`, `ends`;
/// `SS2_RIDES_SECONDS` how long each is driven on at the end of its drive.
#[test]
fn every_ride_driven() {
    let (Ok(dir), Ok(levels)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_RIDES_LEVEL"),
    ) else {
        eprintln!("skipped: no game data, or no level asked for");
        return;
    };
    ss2_core::logging::init_for_tests();
    let split = |key: &str| -> Vec<String> {
        std::env::var(key)
            .ok()
            .map(|v| v.split(',').map(str::to_owned).collect())
            .unwrap_or_default()
    };
    let asked = Asked {
        only: split("SS2_RIDES_ONLY"),
        phases: split("SS2_RIDES_PHASES"),
        seconds: std::env::var("SS2_RIDES_SECONDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8.0),
        all: std::env::var_os("SS2_RIDES_ALL").is_some(),
        numbers: split("SS2_RIDES_NUMBER")
            .iter()
            .filter_map(|n| n.parse().ok())
            .collect(),
    };
    let mut total = 0;
    for name in super::sweep::asked_levels(&dir, &levels, "SS2_RIDES_PART") {
        if asked.wants("list") {
            total += list(&name, &asked);
        }
        if asked.wants("offer") || asked.wants("drive") || asked.wants("ends") {
            rides_of_level(&name, &asked);
        }
    }
    eprintln!("RIDES {total} rides listed");
}
