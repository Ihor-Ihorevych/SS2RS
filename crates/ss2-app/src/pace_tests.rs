//! The same game at every frame rate (roadmap T03-107): one scripted stretch of play (walk, turn with the mouse by the same
//! hand movement, jump, strafe, shoot each weapon, zoom, be near a fight) is played through the app with no window at 15, 20,
//! 30, 60, 75, 144, 240, 500 and 1000 frames a second, with an uneven pace (5 ms and 30 ms in turn) and with hitches (a frame
//! of 200 ms every 3 s, one of 2 s every 15 s), and what came of it is printed side by side: where the player is, how far
//! he turned, how high he jumped, what the shots spent and did, whether a short press was lost, how evenly the drawn camera
//! moved from frame to frame. How to start it: `docs/SCENARIOS.md`, "The same game at every frame rate". Needs the game data
//! and does nothing unless `SS2_PACE` is set (to `1`, or to the rates, comma separated, with `u` for the uneven pace and
//! `h` for the hitches).
//!
//! The time of the script is exact (frames end at whole nanoseconds of it); a key or a mouse movement that falls inside a frame
//! is seen by that whole frame, as the app's own loop reads its input once per frame. An event on the end of a frame is seen by
//! the next one, so the rates that divide 1/60 s agree on when a key went down.

use super::*;
use ss2_sim::{Record, RecordValue, Transform};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

/// The level the stretch is played on: a plain one with room round its start.
const LEVEL: &str = "1_1_jungle";
/// Weapon indices below this (see `sweep`).
const WEAPON_COUNT: u16 = 17;
/// What one weapon gets: time to come up, to shoot, and what is left to end.
const COME_UP: f64 = 1.5;
const SHOOT: f64 = 2.0;
const SEGMENT: f64 = 4.0;
/// When the first weapon's segment starts.
const FIRST: f64 = 13.0;
/// The weapon the eight taps are made with.
const TAP_WEAPON: u16 = 3;
const KLEER: &str = "Content/SeriousSam2/Databases/Puppets/Enemies/Kleer.ep";

/// Something that happens at a time of the script.
#[derive(Clone, Debug)]
enum Do {
    Down(&'static str),
    Up(&'static str),
    /// Put the weapon in hand (it comes up in its own time).
    Weapon(u16),
    /// Put the player back at the start, looking at the dummy, with all the ammunition, the dummy whole.
    Aim,
    /// A dummy that stands there, made once.
    Dummy,
    /// A snapshot is taken of the state after the last frame that ends at or before this time.
    Mark(String),
    /// The player is put by the nearest living enemy of the level and left to it (no health is given back after this).
    Fight,
}

/// The mouse moves `dx`, `dy` counts a second from `from` to `to`.
#[derive(Clone, Copy, Debug)]
struct Turn {
    from: f64,
    to: f64,
    dx: f32,
    dy: f32,
}

struct Script {
    events: Vec<(f64, Do)>,
    turns: Vec<Turn>,
    end: f64,
}

/// What the stretch is: the same for every rate.
fn script() -> Script {
    let mut s = Script {
        events: Vec::new(),
        turns: Vec::new(),
        end: 0.0,
    };
    let mut at = |t: f64, what: Do| s.events.push((t, what));
    let mark = |name: &str| Do::Mark(name.to_owned());
    at(0.0, mark("start"));
    // A turn with the mouse, then a walk straight on, a long jump, a tap of a jump, strafing, looking up and walking round a bend.
    at(1.0, Do::Down(crate::controls::MOVE_FORWARD));
    at(3.0, Do::Up(crate::controls::MOVE_FORWARD));
    at(3.0, mark("walked"));
    at(3.5, Do::Down(crate::controls::JUMP));
    at(3.6, Do::Up(crate::controls::JUMP));
    at(5.0, mark("jumped"));
    // A press of 8 ms: shorter than a frame at 60.
    at(5.0, Do::Down(crate::controls::JUMP));
    at(5.0 + 0.008, Do::Up(crate::controls::JUMP));
    at(6.5, mark("tapped"));
    at(6.5, Do::Down(crate::controls::MOVE_RIGHT));
    at(7.5, Do::Up(crate::controls::MOVE_RIGHT));
    at(7.5, Do::Down(crate::controls::MOVE_LEFT));
    at(8.5, Do::Up(crate::controls::MOVE_LEFT));
    at(8.5, mark("strafed"));
    at(10.0, Do::Down(crate::controls::MOVE_FORWARD));
    at(10.5, mark("bend_a"));
    at(11.0, mark("bend_b"));
    at(11.5, mark("bend_c"));
    at(12.0, Do::Up(crate::controls::MOVE_FORWARD));
    at(12.0, mark("bend"));
    // Each weapon: it comes up, then 2 s of the trigger, at a dummy.
    let first = FIRST;
    at(first - 0.5, Do::Dummy);
    for weapon in 1..WEAPON_COUNT {
        let t = FIRST + f64::from(weapon - 1) * SEGMENT;
        at(t, Do::Aim);
        at(t, Do::Weapon(weapon));
        // The sniper is zoomed in 1 s before the end of the shooting, looked at 0.5 s later.
        if weapon == ss2_game::sniper_zoom::SNIPER {
            at(t + COME_UP, Do::Down(crate::controls::ALT_FIRE));
            at(t + COME_UP + 0.016, Do::Up(crate::controls::ALT_FIRE));
            at(t + COME_UP + 0.5, mark("zoom_half"));
            at(t + COME_UP + 1.0, mark("zoom_one"));
            at(t + SEGMENT - 0.2, Do::Down(crate::controls::ALT_FIRE));
            at(t + SEGMENT - 0.2 + 0.016, Do::Up(crate::controls::ALT_FIRE));
        }
        at(t + COME_UP, Do::Down(crate::controls::FIRE));
        at(t + COME_UP + SHOOT, Do::Up(crate::controls::FIRE));
        at(t + SEGMENT, mark(&format!("w{weapon:02}")));
    }
    let taps = first + f64::from(WEAPON_COUNT - 1) * SEGMENT;
    // Eight taps of 8 ms on the weapon that fires on a press, a second apart (it needs about that between shots).
    at(taps, Do::Aim);
    at(taps, Do::Weapon(TAP_WEAPON));
    for n in 0..8 {
        let t = taps + 2.0 + f64::from(n);
        at(t, Do::Down(crate::controls::FIRE));
        at(t + 0.008, Do::Up(crate::controls::FIRE));
    }
    at(taps + 11.0, mark("taps"));
    // Near a fight, standing, for 10 s.
    let fight = taps + 11.0;
    at(fight, Do::Fight);
    at(fight + 10.0, mark("fight"));
    s.end = fight + 10.0;
    // The mouse: a turn to the right while the walk starts, up and down, and a turn while walking round the bend.
    s.turns = vec![
        Turn {
            from: 0.5,
            to: 1.5,
            dx: 800.0,
            dy: 0.0,
        },
        Turn {
            from: 8.5,
            to: 9.5,
            dx: 0.0,
            dy: 120.0,
        },
        Turn {
            from: 10.0,
            to: 12.0,
            dx: -500.0,
            dy: 0.0,
        },
    ];
    // `SS2_PACE_ONLY=3,4,taps,fight`: only those weapons' segments, the eight taps and the fight (a short look at one thing).
    if let Ok(only) = std::env::var("SS2_PACE_ONLY") {
        let words: Vec<&str> = only.split(',').map(str::trim).collect();
        let list: Vec<u16> = words.iter().filter_map(|w| w.parse().ok()).collect();
        let (taps_on, fight_on) = (words.contains(&"taps"), words.contains(&"fight"));
        let (taps_at, fight_at) = (taps, fight);
        let bend_on = words.contains(&"bend");
        s.events.retain(|(t, what)| {
            if bend_on {
                return *t < first - 0.5;
            }
            if matches!(what, Do::Dummy) || *t == 0.0 {
                return true;
            }
            if matches!(what, Do::Mark(n) if n == "taps") {
                return taps_on;
            }
            if *t >= fight_at {
                return fight_on;
            }
            if *t >= taps_at {
                return taps_on;
            }
            let segment = ((t - first) / SEGMENT).floor();
            // The mark at the very end of a segment belongs to it.
            let segment = if matches!(what, Do::Mark(_)) && ((t - first) % SEGMENT).abs() < 1e-9 {
                segment - 1.0
            } else {
                segment
            };
            *t >= first - 0.5 && segment >= 0.0 && list.contains(&(segment as u16 + 1))
        });
        // What is left starts at the first weapon's time: the idle time before the taps and the fight is cut.
        let cut = if !list.is_empty() {
            0.0
        } else if taps_on {
            taps - first
        } else {
            fight - first
        };
        for (t, what) in &mut s.events {
            if *t >= first - 0.5 && !matches!(what, Do::Dummy) {
                *t -= cut;
            }
        }
        s.end = if fight_on {
            fight + 10.0 - cut
        } else if taps_on {
            taps + 11.0 - cut
        } else {
            first + f64::from(list.iter().copied().max().unwrap_or(1)) * SEGMENT
        };
        if bend_on {
            s.end = first - 0.5;
        } else {
            s.turns.clear();
        }
    }
    s
}

/// A pace: when each frame ends, in nanoseconds of the script, until `end` seconds are over.
fn frame_ends(pace: &str, end: f64) -> Vec<u64> {
    let total = (end * 1e9) as u64;
    let mut ends = Vec::new();
    match pace {
        "u" => {
            let mut t = 0;
            let mut long = false;
            while t < total {
                t += if long { 30_000_000 } else { 5_000_000 };
                long = !long;
                ends.push(t);
            }
        }
        "h" => {
            let (mut t, mut next_short, mut next_long) =
                (0u64, 3_000_000_000u64, 15_000_000_000u64);
            while t < total {
                t += if t >= next_long {
                    next_long += 15_000_000_000;
                    2_000_000_000
                } else if t >= next_short {
                    next_short += 3_000_000_000;
                    200_000_000
                } else {
                    16_666_667
                };
                ends.push(t);
            }
        }
        fps => {
            let fps: f64 = fps.parse().expect("a frame rate");
            let mut k = 1u64;
            loop {
                let t = (k as f64 * 1e9 / fps).round() as u64;
                ends.push(t);
                if t >= total {
                    break;
                }
                k += 1;
            }
        }
    }
    ends
}

/// What a mark saw.
#[derive(Clone, Debug, Default)]
struct Snap {
    feet: Vec3,
    yaw: f32,
    pitch: f32,
    health: f32,
    ammo: u32,
    play_time: f32,
    kills: u32,
    dummy: f32,
    zoom: f32,
    deaths: u32,
    weapon: Option<u16>,
    alive: bool,
}

/// One run.
#[derive(Default)]
struct Report {
    pace: String,
    marks: BTreeMap<String, Snap>,
    /// The drawn camera after each frame: when it ended (ns), where it was.
    drawn: Vec<(u64, Vec3)>,
    /// The nearest enemy at the fight, after each frame.
    foe: Vec<(u64, Vec3)>,
    /// The highest the player was in the stretch of the long jump and of the tap, above where he stood.
    rise_long: f32,
    rise_tap: f32,
    frames: usize,
    /// A hash of every drawn camera position and the turn of the view: equal for two runs that played the same.
    fingerprint: u64,
    wall: f32,
    /// All the ammunition the player holds when he is given everything.
    full_ammo: u32,
}

fn total_ammo(d: &Driver) -> u32 {
    let Some(weapons) = d.playing().and_then(|p| p.weapons.as_ref()) else {
        return 0;
    };
    use AmmoKind::*;
    [
        Bullets,
        Shells,
        Rockets,
        Grenades,
        Plasma,
        Klodovik,
        CannonBalls,
        SeriousBombs,
        SniperBullets,
        Napalm,
        HandGrenades,
    ]
    .into_iter()
    .map(|k| weapons.ammo().count(k))
    .sum()
}

fn yaw_pitch(d: &Driver) -> (f32, f32) {
    let f = d.session().camera().forward();
    (f.x.atan2(-f.z), f.y.asin())
}

fn snap(d: &Driver, dummy: Option<EntityId>) -> Snap {
    let s = d.session();
    let (yaw, pitch) = yaw_pitch(d);
    Snap {
        feet: s.feet(),
        yaw,
        pitch,
        health: s.health(),
        ammo: total_ammo(d),
        play_time: s.stats().time,
        kills: s.stats().kills,
        dummy: dummy
            .and_then(|id| s.gameplay().puppet(id))
            .map_or(f32::NAN, |p| p.health),
        zoom: d
            .playing()
            .and_then(|p| p.sniper_zoom.as_ref())
            .map_or(1.0, SniperZoom::fov_multiplier),
        deaths: s.deaths(),
        weapon: d
            .playing()
            .and_then(|p| p.weapons.as_ref())
            .and_then(PlayerWeapons::current),
        alive: s.vitals().is_alive(),
    }
}

fn send(d: &mut Driver, event: InputEvent) {
    run_script(&mut d.a, [event.into()]);
}

fn key(d: &mut Driver, action: &str, pressed: bool) {
    let event = d.a.controls.keys().bindings(action).iter().find_map(|b| {
        use ss2_platform_api::Binding;
        match b {
            Binding::Key(key) => Some(InputEvent::Key {
                key: *key,
                pressed,
                repeat: false,
            }),
            Binding::Mouse(button) => Some(InputEvent::MouseButton {
                button: *button,
                pressed,
            }),
            _ => None,
        }
    });
    send(d, event.unwrap_or_else(|| panic!("{action} has no key")));
}

fn spawn_dummy(d: &mut Driver, at: Vec3) -> EntityId {
    let health = 1_000_000;
    let record = Record {
        placement: Some(Transform::from_translation([at.x, at.y, at.z])),
        ..Record::new(900_001, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(900_001))
    .member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(KLEER.into()),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(health))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(health))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
    .member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::Ref(None),
    );
    let vfs = d.a.levels.vfs().expect("the install");
    let playing = match &mut d.a.phase {
        Some(Phase::Playing(p)) => p,
        _ => panic!("not playing"),
    };
    let report = playing.session.gameplay_mut().spawn_records(&[record]);
    let entity = report.entities[0].1.expect("the dummy spawned");
    playing.session.resolve_enemy_attacks(vfs);
    let puppet = playing.session.gameplay_mut().puppet_mut(entity).unwrap();
    (puppet.health, puppet.max_health) = (health as f32, health as f32);
    entity
}

/// Play the script at `pace`.
fn run(pace: &str, script: &Script, keep_drawn: bool) -> Report {
    let began = Instant::now();
    let mut d = Driver::start(LEVEL).expect("game data");
    d.a.game.video.max_fps = 0;
    // What the app saves by itself goes into a folder of its own.
    let saves = tempfile::tempdir().expect("a folder");
    d.a.save_dir = Some(saves.path().to_path_buf());
    let mut report = Report {
        pace: pace.to_owned(),
        ..Report::default()
    };
    let ends = frame_ends(pace, script.end + 0.05);
    let feet0 = d.session().feet();
    let forward0 = d.session().camera().forward();
    let ahead = Vec3::new(forward0.x, 0.0, forward0.z).normalize_or_zero();
    let mut dummy = None;
    let mut refill = true;
    let trace = std::env::var_os("SS2_PACE_TRACE").is_some();
    let path = std::env::var_os("SS2_PACE_PATH").is_some();
    let mut events: Vec<&(f64, Do)> = script.events.iter().collect();
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut next = 0;
    let mut marks: Vec<(u64, String)> = Vec::new();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut previous = 0u64;
    let (mut y0, mut foe) = (f32::NAN, None::<EntityId>);
    for (index, &end) in ends.iter().enumerate() {
        let (from, to) = (previous as f64 / 1e9, end as f64 / 1e9);
        // A mark is the state after the last frame that ended at or before it: taken before this frame's events and frame, which
        // may hold the next thing the script does (at paces whose frames do not end on a whole second of it).
        for (time, what) in &script.events {
            if let Do::Mark(name) = what
                && !marks.iter().any(|(_, n)| n == name)
                && ((time * 1e9).round() as u64) < end
            {
                marks.push((previous, name.clone()));
                report.marks.insert(name.clone(), snap(&d, dummy));
            }
        }
        // What happened before this frame ended, and not at its very end.
        while next < events.len() && ((events[next].0 * 1e9).round() as u64) < end {
            let (time, what) = events[next];
            next += 1;
            match what {
                Do::Down(a) => key(&mut d, a, true),
                Do::Up(a) => key(&mut d, a, false),
                Do::Weapon(w) => d.a.request_weapon_switch(SwitchRequest::Index(*w)),
                Do::Dummy => {
                    let spot = feet0 + ahead * 8.0;
                    dummy = Some(spawn_dummy(&mut d, spot));
                    eprintln!(
                        "PACE dummy at {spot} (the start {feet0}, ahead {ahead}): there {}",
                        dummy.is_some_and(|id| d.session().gameplay().puppet(id).is_some())
                    );
                }
                Do::Aim => {
                    if dummy.is_some_and(|id| d.session().gameplay().puppet(id).is_none()) {
                        let spot = feet0 + ahead * 8.0;
                        dummy = Some(spawn_dummy(&mut d, spot));
                    }
                    super::sweep::give_everything(&mut d);
                    report.full_ammo = total_ammo(&d);
                    d.teleport(feet0);
                    if let Some(id) = dummy
                        && let Some(at) = d.session().gameplay().puppet(id).map(|p| p.position)
                    {
                        d.playing_mut().session.look_at(at + Vec3::Y * 1.0);
                        let p = d.playing_mut().session.gameplay_mut().puppet_mut(id);
                        if let Some(p) = p {
                            p.health = p.max_health;
                        }
                    }
                }
                Do::Fight => {
                    refill = false;
                    let here = d.session().feet();
                    let all: Vec<_> = d.session().gameplay().alive_puppets().collect();
                    eprintln!(
                        "PACE fight: {} alive puppets, {} present, {} with a brain",
                        all.len(),
                        all.iter().filter(|p| p.present()).count(),
                        all.iter().filter(|p| p.brain.is_some()).count()
                    );
                    for p in &all {
                        eprintln!("PACE   {:?} {:?} {}", p.params_path, p.position, p.health);
                    }
                    let near = d
                        .session()
                        .gameplay()
                        .alive_puppets()
                        .filter(|p| {
                            Some(p.entity) != dummy
                                && p.brain.is_some()
                                && p.alignment == ss2_game::entities::Alignment::Evil
                        })
                        .min_by(|a, b| {
                            a.position
                                .distance(here)
                                .total_cmp(&b.position.distance(here))
                        })
                        .map(|p| (p.entity, p.position));
                    if let Some((id, at)) = near {
                        foe = Some(id);
                        eprintln!(
                            "PACE fight: {:?} at {at}",
                            d.session()
                                .gameplay()
                                .puppet(id)
                                .and_then(|p| p.params_path.clone())
                        );
                        let side = Vec3::new(7.0, 0.5, 0.0);
                        d.teleport(at + side);
                        d.playing_mut().session.look_at(at);
                    }
                    let _ = time;
                }
                Do::Mark(_) => {}
            }
        }
        // The mouse: the part of each turn that lies in this frame.
        let (mut dx, mut dy) = (0.0f32, 0.0f32);
        for turn in &script.turns {
            let overlap = (to.min(turn.to) - from.max(turn.from)).max(0.0) as f32;
            dx += turn.dx * overlap;
            dy += turn.dy * overlap;
        }
        if dx != 0.0 || dy != 0.0 {
            send(&mut d, InputEvent::MouseMotion { dx, dy });
        }
        if refill {
            d.playing_mut().session.set_vitals(100.0, 100.0);
        }
        let delta = Duration::from_nanos(end - previous);
        let _ = d.a.frame(&FrameInfo {
            index: index as u64,
            delta,
        });
        previous = end;
        if !d.on_level() {
            break;
        }
        if path && to > 10.0 && to < 12.0 && (to * 40.0).floor() != (from * 40.0).floor() {
            let (yaw, _) = yaw_pitch(&d);
            let feet = d.session().feet();
            eprintln!(
                "PACE path {to:.3} {:.3} {:.3} {:.3} yaw {:.2}",
                feet.x,
                feet.z,
                feet.y,
                yaw.to_degrees()
            );
        }
        if trace && to >= FIRST - 0.5 {
            eprintln!(
                "PACE trace {to:.3} fire {} ammo {} play {:.3}",
                d.a.controls.fire_held(),
                total_ammo(&d),
                d.session().stats().time
            );
        }
        report.frames += 1;
        let camera = d.session().rendered_camera(16.0 / 9.0);
        camera
            .position
            .to_array()
            .map(|v| v.to_bits())
            .hash(&mut hasher);
        camera
            .forward()
            .to_array()
            .map(|v| v.to_bits())
            .hash(&mut hasher);
        if keep_drawn {
            report.drawn.push((end, camera.position));
            if let Some(p) = foe.and_then(|id| d.session().gameplay().puppet(id)) {
                report.foe.push((end, p.position));
            }
        }
        // The heights of the two jumps.
        let t = to;
        if (3.4..3.5).contains(&t) || (4.9..5.0).contains(&t) {
            y0 = d.session().feet().y;
        }
        if (3.5..5.0).contains(&t) {
            report.rise_long = report.rise_long.max(d.session().feet().y - y0);
        }
        if (5.0..6.5).contains(&t) {
            report.rise_tap = report.rise_tap.max(d.session().feet().y - y0);
        }
    }
    report.fingerprint = hasher.finish();
    report.wall = began.elapsed().as_secs_f32();
    report
}

/// How unevenly the drawn camera moved between `from` and `to` seconds: the spread of its speed from frame to frame, and the
/// worst frame, both as a share of the mean speed (level plane).
fn evenness(drawn: &[(u64, Vec3)], from: f64, to: f64) -> (f32, f32) {
    let mut speeds = Vec::new();
    for pair in drawn.windows(2) {
        let (t0, t1) = (pair[0].0 as f64 / 1e9, pair[1].0 as f64 / 1e9);
        if t0 < from || t1 > to {
            continue;
        }
        let step = pair[1].1 - pair[0].1;
        speeds.push(Vec3::new(step.x, 0.0, step.z).length() / (t1 - t0) as f32);
    }
    if speeds.len() < 2 {
        return (f32::NAN, f32::NAN);
    }
    let mean = speeds.iter().sum::<f32>() / speeds.len() as f32;
    let spread =
        (speeds.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / speeds.len() as f32).sqrt();
    let worst = speeds.iter().map(|v| (v - mean).abs()).fold(0.0, f32::max);
    (spread / mean, worst / mean)
}

/// The pace names asked for: `SS2_PACE` is `1` for all of them or a list.
fn asked() -> Vec<String> {
    let Ok(value) = std::env::var("SS2_PACE") else {
        return Vec::new();
    };
    if value == "1" {
        return [
            "15", "20", "30", "60", "75", "144", "240", "500", "1000", "u", "h",
        ]
        .map(str::to_owned)
        .to_vec();
    }
    value.split(',').map(str::to_owned).collect()
}

fn name_of(pace: &str) -> String {
    match pace {
        "u" => "5/30ms".to_owned(),
        "h" => "hitch".to_owned(),
        fps => fps.to_owned(),
    }
}

#[test]
fn the_same_stretch_at_every_frame_rate() {
    let rates = asked();
    if rates.is_empty() || ss2_testkit::game_data_dir().is_err() {
        eprintln!("skipped: SS2_PACE is not set, or there is no game data");
        return;
    }
    let script = script();
    let mut reports = Vec::new();
    for pace in &rates {
        eprintln!("PACE running {}", name_of(pace));
        let report = run(pace, &script, true);
        eprintln!(
            "PACE ran {} in {:.0} s, {} frames",
            name_of(pace),
            report.wall,
            report.frames
        );
        reports.push(report);
    }
    let mut out = String::new();
    let mut row = |label: &str, cell: &dyn Fn(&Report) -> String| {
        let mut line = format!("{label:<22}");
        for r in &reports {
            line += &format!("{:>13}", cell(r));
        }
        out += &line;
        out += "\n";
    };
    row("fps", &|r| name_of(&r.pace));
    row("frames", &|r| r.frames.to_string());
    row("fingerprint", &|r| {
        format!("{:08x}", r.fingerprint & 0xffff_ffff)
    });
    row("drawn: speed spread", &|r| {
        format!("{:.3}", evenness(&r.drawn, 1.5, 3.0).0)
    });
    row("drawn: worst frame", &|r| {
        format!("{:.3}", evenness(&r.drawn, 1.5, 3.0).1)
    });
    row("jump rise (m)", &|r| format!("{:.3}", r.rise_long));
    row("tap jump rise (m)", &|r| format!("{:.3}", r.rise_tap));
    for name in [
        "start", "walked", "jumped", "tapped", "strafed", "bend_a", "bend_b", "bend_c", "bend",
    ] {
        row(&format!("{name}: x"), &|r| {
            format!("{:.3}", r.marks.get(name).map_or(f32::NAN, |s| s.feet.x))
        });
        row(&format!("{name}: z"), &|r| {
            format!("{:.3}", r.marks.get(name).map_or(f32::NAN, |s| s.feet.z))
        });
        row(&format!("{name}: y"), &|r| {
            format!("{:.3}", r.marks.get(name).map_or(f32::NAN, |s| s.feet.y))
        });
        row(&format!("{name}: yaw deg"), &|r| {
            format!(
                "{:.2}",
                r.marks.get(name).map_or(f32::NAN, |s| s.yaw.to_degrees())
            )
        });
        row(&format!("{name}: pitch deg"), &|r| {
            format!(
                "{:.2}",
                r.marks.get(name).map_or(f32::NAN, |s| s.pitch.to_degrees())
            )
        });
        row(&format!("{name}: play time"), &|r| {
            format!("{:.3}", r.marks.get(name).map_or(f32::NAN, |s| s.play_time))
        });
    }
    for weapon in 1..WEAPON_COUNT {
        let name = format!("w{weapon:02}");
        row(&format!("{name}: ammo spent"), &|r| {
            r.marks.get(&name).map_or("-".into(), |s| {
                r.full_ammo.saturating_sub(s.ammo).to_string()
            })
        });
        row(&format!("{name}: held"), &|r| {
            r.marks.get(&name).map_or("-".into(), |s| {
                format!("{:?}{}", s.weapon, if s.alive { "" } else { " dead" })
            })
        });
        row(&format!("{name}: dummy hurt"), &|r| {
            r.marks
                .get(&name)
                .map_or("-".into(), |s| format!("{:.0}", 1_000_000.0 - s.dummy))
        });
    }
    for name in ["zoom_half", "zoom_one"] {
        row(&format!("{name}: fov x"), &|r| {
            format!("{:.3}", r.marks.get(name).map_or(f32::NAN, |s| s.zoom))
        });
    }
    // Eight taps: a shot each if none was lost.
    row("taps: ammo spent", &|r| {
        r.marks.get("taps").map_or("-".into(), |s| {
            r.full_ammo.saturating_sub(s.ammo).to_string()
        })
    });
    row("taps: dummy hurt", &|r| {
        r.marks
            .get("taps")
            .map_or("-".into(), |s| format!("{:.0}", 1_000_000.0 - s.dummy))
    });
    row("fight: health", &|r| {
        r.marks
            .get("fight")
            .map_or("-".into(), |s| format!("{:.1}", s.health))
    });
    row("fight: deaths", &|r| {
        r.marks
            .get("fight")
            .map_or("-".into(), |s| s.deaths.to_string())
    });
    row("fight: kills", &|r| {
        r.marks
            .get("fight")
            .map_or("-".into(), |s| s.kills.to_string())
    });
    row("end: play time", &|r| {
        r.marks
            .get("fight")
            .map_or("-".into(), |s| format!("{:.2}", s.play_time))
    });
    row("foe: moved (m)", &|r| match (r.foe.first(), r.foe.last()) {
        (Some(a), Some(b)) => format!("{:.2}", a.1.distance(b.1)),
        _ => "-".into(),
    });
    eprintln!("{out}");
    if let Some(path) = std::env::var_os("SS2_PACE_OUT") {
        std::fs::write(path, &out).expect("written");
    }
}
