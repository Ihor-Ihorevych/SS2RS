//! The campaign sweep (roadmap T09-855): each level is loaded by the app and played with no window by
//! a seeded stream of keys and mouse, from its start and from each later chapter. It looks for what
//! unit tests cannot: panics, numbers that are not finite, things that leave the level, slow ticks,
//! counts that only grow, and a quick save that does not play on the same. It does not try to win.
//! How to start it: `docs/SCENARIOS.md`. Needs the game data.

use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// How far outside the level's box something counts as gone, metres.
const OUT: f32 = 100.0;
/// A tick slower than this is reported, after the first second.
const SLOW: Duration = Duration::from_millis(50);
/// Weapon indices are below this.
const WEAPONS: u16 = 17;
/// A puppet that has fallen further than this is reported, metres.
const LONG_FALL: f32 = 30.0;

/// A xorshift: the same stream for the same level, chapter and seed.
pub(super) struct Stream(u64);

impl Stream {
    pub(super) fn new(name: &str, seed: u64) -> Self {
        let hash = name.bytes().fold(seed ^ 0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        Self(hash | 1)
    }

    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    pub(super) fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// What a level showed.
#[derive(Default)]
pub(super) struct Seen {
    /// Broken: a number that is not finite. The test fails on these.
    pub(super) broken: BTreeSet<String>,
    /// To be looked at, once per thing.
    pub(super) odd: BTreeMap<String, String>,
    /// The slowest ticks: milliseconds and when.
    slowest: Vec<(f32, String)>,
    slow_ticks: u32,
    /// How long each part was played, seconds of the game, and whether the save was compared.
    played: Vec<String>,
    compared: bool,
}

pub(super) fn hold(d: &mut Driver, action: &str, pressed: bool) {
    let binding = d.a.controls.keys().bindings(action).iter().find_map(|b| {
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
    if let Some(event) = binding {
        run_script(&mut d.a, [event.into()]);
    }
}

/// Give the player [`every_weapon`].
pub(super) fn give_everything(d: &mut Driver) {
    if let Some(weapons) = d.playing_mut().weapons.as_mut() {
        every_weapon(weapons);
    }
}

/// Every weapon, and ammunition of every kind to its cap.
pub(super) fn every_weapon(weapons: &mut PlayerWeapons) {
    for index in 1..WEAPONS {
        weapons.receive_weapon(index);
    }
    use AmmoKind::*;
    for kind in [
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
    ] {
        let cap = weapon_data::ammo_cap(kind);
        weapons.ammo_mut().set_cap(kind, cap);
        weapons.ammo_mut().add(kind, cap);
    }
}

/// How many of each thing that could pile up there is now.
fn counts(d: &Driver) -> [(&'static str, usize); 6] {
    let p = d.playing().expect("playing");
    let g = p.session.gameplay();
    [
        ("entities", g.model().entities().len()),
        ("puppets", g.puppet_count()),
        ("corpses", g.corpses().count()),
        ("projectiles", p.session.projectiles().len()),
        (
            "particles",
            p.particles
                .as_ref()
                .map_or(0, LevelParticles::live_particles),
        ),
        ("debris", p.debris.pieces().len()),
    ]
}

pub(super) fn check(d: &Driver, at: &str, seen: &mut Seen) {
    let Some(p) = d.playing() else {
        return;
    };
    let session = &p.session;
    let Some(bounds) = session.scene().bounds() else {
        return;
    };
    let (low, high) = (bounds.min - Vec3::splat(OUT), bounds.max + Vec3::splat(OUT));
    let mut place = |what: String, at_place: Vec3| {
        if !at_place.is_finite() {
            seen.broken
                .insert(format!("{at}: {what}: place {at_place}"));
        } else if at_place.cmplt(low).any() || at_place.cmpgt(high).any() {
            seen.odd
                .entry(format!("{what} outside the box"))
                .or_insert_with(|| {
                    format!("{at}: {at_place} (box {} to {})", bounds.min, bounds.max)
                });
        }
    };
    place("player".into(), session.feet());
    place("camera".into(), session.camera().position);
    let g = session.gameplay();
    for puppet in g.alive_puppets().filter(|puppet| puppet.present()) {
        let kind = puppet
            .params_path
            .as_deref()
            .and_then(|s| s.rsplit('/').next())
            .unwrap_or("?");
        place(format!("puppet {kind}"), puppet.position);
        if !puppet.velocity.is_finite() {
            place(format!("puppet {kind} speed"), puppet.velocity);
        }
    }
    for at_place in session.projectiles().positions() {
        if !at_place.is_finite() {
            place("projectile".into(), at_place);
        }
    }
    // The game removes what is 100 m under the level, so a fall is seen while it lasts.
    for puppet in g.alive_puppets().filter(|puppet| puppet.present()) {
        let fallen = match puppet.ground.footing() {
            ss2_game::ground::Footing::Falling { peak, .. } => peak - puppet.position.y,
            _ => 0.0,
        };
        if fallen > LONG_FALL || puppet.position.y < bounds.min.y - 5.0 {
            let kind = puppet
                .params_path
                .as_deref()
                .and_then(|s| s.rsplit('/').next())
                .unwrap_or("?");
            seen.odd
                .entry(format!("puppet {kind} falls"))
                .or_insert_with(|| format!("{at}: {fallen:.0} m, now at {}", puppet.position));
        }
    }
    let vitals = session.vitals();
    if !vitals.health().is_finite() || !vitals.armor().is_finite() {
        seen.broken
            .insert(format!("{at}: health or armour not finite"));
    }
}

/// Play `seconds` of seeded input.
fn play(d: &mut Driver, name: &str, seconds: f32, seed: u64, seen: &mut Seen) {
    let mut rng = Stream::new(name, seed);
    let start = d.time();
    let moves = [
        crate::controls::MOVE_FORWARD,
        crate::controls::MOVE_BACKWARD,
        crate::controls::MOVE_LEFT,
        crate::controls::MOVE_RIGHT,
        crate::controls::JUMP,
        crate::controls::CROUCH,
        crate::controls::FIRE,
        crate::controls::ALT_FIRE,
    ];
    let mut turn = (0.0, 0.0);
    // Nothing has been made yet at 0 s, so the first sample is later.
    let (mut next, mut next_weapon, mut next_sample, mut next_board) = (0.0, 0.0, 5.0, 12.0);
    let mut weapon = 1 + rng.below(u64::from(WEAPONS) - 1) as u16;
    let mut samples: Vec<[(&str, usize); 6]> = Vec::new();
    give_everything(d);
    while d.time() - start < seconds && d.on_level() {
        let t = d.time() - start;
        if t >= next {
            next = t + 0.25 + rng.below(8) as f32 * 0.2;
            turn = (rng.below(41) as f32 - 20.0, rng.below(11) as f32 - 5.0);
            for (i, action) in moves.into_iter().enumerate() {
                let on = match i {
                    0 => !rng.one_in(3),
                    1..=3 => rng.one_in(5),
                    4 | 5 => rng.one_in(6),
                    6 => !rng.one_in(3),
                    _ => rng.one_in(8),
                };
                hold(d, action, on);
            }
            for action in [crate::controls::USE, crate::controls::GRENADE] {
                if rng.one_in(4) {
                    hold(d, action, true);
                    d.frame();
                    hold(d, action, false);
                }
            }
        }
        if t >= next_weapon {
            next_weapon = t + 3.0;
            give_everything(d);
            if d.on_level() {
                d.a.request_weapon_switch(SwitchRequest::Index(weapon));
            }
            weapon = weapon % (WEAPONS - 1) + 1;
        }
        // Board what there is: go to a ride and press use.
        if t >= next_board && d.on_level() {
            next_board = t + 20.0;
            let g = d.session().gameplay();
            let feet = d.session().feet();
            let ride = g
                .rides()
                .filter_map(|id| g.entity_position(id))
                .min_by(|a, b| a.distance(feet).total_cmp(&b.distance(feet)));
            if let Some(at) = ride {
                d.teleport(at + Vec3::new(1.5, 0.5, 0.0));
                d.frame();
                if d.on_level() {
                    d.playing_mut().session.look_at(at);
                }
                hold(d, crate::controls::USE, true);
                d.frame();
                hold(d, crate::controls::USE, false);
            }
        }
        run_script(
            &mut d.a,
            [InputEvent::MouseMotion {
                dx: turn.0,
                dy: turn.1,
            }
            .into()],
        );
        let lost = d
            .playing()
            .map(|p| (p.session.deaths(), p.session.respawns(), p.session.feet()));
        let began = Instant::now();
        d.frame();
        let took = began.elapsed();
        let at = format!("{name} t={t:.1}");
        if t > 1.0 && took > SLOW {
            seen.slow_ticks += 1;
            seen.slowest.push((took.as_secs_f32() * 1e3, at.clone()));
            seen.slowest.sort_by(|a, b| b.0.total_cmp(&a.0));
            seen.slowest.truncate(3);
        }
        check(d, &at, seen);
        if let (Some((deaths, respawns, feet)), Some(p)) = (lost, d.playing())
            && (p.session.deaths() > deaths || p.session.respawns() > respawns)
        {
            seen.odd
                .entry("the player died or was put back".into())
                .or_insert_with(|| format!("{at}: from {feet}"));
        }
        if t >= next_sample && d.on_level() {
            next_sample = t + 5.0;
            samples.push(counts(d));
        }
    }
    seen.played
        .push(format!("{name}: {:.0} of {seconds:.0} s", d.time() - start));
    for action in moves {
        hold(d, action, false);
    }
    if samples.len() >= 3 {
        for i in 0..6 {
            let series: Vec<usize> = samples.iter().map(|s| s[i].1).collect();
            let rising = series.windows(2).all(|w| w[1] >= w[0]);
            let last = *series.last().expect("sampled");
            if rising && last > series[0] * 2 + 50 {
                seen.odd
                    .entry(format!("{} only grow", samples[0][i].0))
                    .or_insert_with(|| format!("{name}: {series:?} every 5 s"));
            }
        }
    }
}

/// A quick save, loaded into a second app, and both left alone for 5 s: the same state after it.
fn save_and_compare(d: &mut Driver, level: &str, seen: &mut Seen) {
    use super::super::save_round_trip_tests::{mp, node_diff, state};
    if !d.on_level() || !d.session().vitals().is_alive() {
        return;
    }
    // What the input devices still hold back (a smoothed mouse) is not the game's state.
    d.wait(1.0);
    if !d.on_level() {
        return;
    }
    let folder = tempfile::tempdir().expect("a folder");
    d.a.save_dir = Some(folder.path().to_path_buf());
    d.a.quick_save();
    crate::save_writer::flush();
    if !folder.path().join(crate::app::saves::QUICK_SAVE).is_file() {
        // Refused mid ride or in a cutscene: nothing to compare.
        seen.odd
            .entry("quick save refused".into())
            .or_insert_with(|| level.into());
        return;
    }
    let Some(mut other) = Driver::start(level) else {
        return;
    };
    other.a.save_dir = Some(folder.path().to_path_buf());
    other.a.refresh_continue();
    let loaded = other
        .a
        .load_save(Some(folder.path().join(crate::app::saves::QUICK_SAVE)));
    if let Err(e) = loaded {
        seen.broken
            .insert(format!("{level}: the save does not load: {e}"));
        return;
    }
    other.until_loaded();
    let mut compare = |a: &mut Driver, b: &mut Driver, when: &str| {
        let (x, weapons_x) = state(&mut a.a);
        let (y, weapons_y) = state(&mut b.a);
        // What the frame sets anew in the weapons (a barred second hand) differs until one has run.
        let weapons_differ = when != "after the load" && weapons_x != weapons_y;
        if x != y || weapons_differ {
            let what = if x != y { "state" } else { "weapons" };
            let mut lines = Vec::new();
            node_diff("", &mp(&x, &mut 0), &mp(&y, &mut 0), &mut lines);
            lines.truncate(12);
            if weapons_differ {
                let from = weapons_x
                    .bytes()
                    .zip(weapons_y.bytes())
                    .position(|(p, q)| p != q)
                    .unwrap_or(0)
                    .saturating_sub(100);
                for weapons in [&weapons_x, &weapons_y] {
                    lines.push(weapons.chars().skip(from).take(200).collect());
                }
            }
            seen.odd
                .entry(format!("save: {what} differs {when}"))
                .or_insert_with(|| format!("{level}: {}", lines.join(" | ")));
        }
    };
    compare(d, &mut other, "after the load");
    for index in 0..300 {
        for app in [&mut d.a, &mut other.a] {
            let _ = app.frame(&FrameInfo { index, delta: DT });
        }
        if !d.on_level() || !other.on_level() {
            return;
        }
    }
    compare(d, &mut other, "after 5 s more");
    seen.compared = true;
    d.a.save_dir = None;
}

/// The level from `chapter` (`None`: its start). `Some` with the names of the later chapters.
fn run(
    level: &str,
    chapter: Option<&str>,
    seconds: f32,
    seed: u64,
    seen: &mut Seen,
) -> Vec<String> {
    let mut d = Driver::start_at(level, chapter).expect("game data");
    d.a.game.video.max_fps = 0;
    let g = d.session().gameplay();
    let chapters: Vec<String> = g
        .chapter_chain()
        .into_iter()
        .skip(1)
        .filter_map(|id| g.entity_name(id).map(str::to_owned))
        .collect();
    let name = chapter.map_or_else(|| level.to_owned(), |c| format!("{level}/{c}"));
    if chapter.is_none() {
        play(&mut d, &name, seconds / 2.0, seed, seen);
        save_and_compare(&mut d, level, seen);
        play(&mut d, &name, seconds / 2.0, seed + 1, seen);
    } else {
        play(&mut d, &name, seconds, seed, seen);
    }
    if d.playing().is_some() {
        let unsupported = d.unsupported().replace('\n', "; ");
        if unsupported != "macros {}; actions {}; targets {}" {
            eprintln!("SWEEP {name}: unsupported: {unsupported}");
        }
    }
    chapters
}

/// The levels `asked` names (commas, or `all` for the campaign), every n-th of them when the
/// variable `part` says `i/n`.
pub(in crate::app) fn asked_levels(dir: &std::path::Path, asked: &str, part: &str) -> Vec<String> {
    let mut levels: Vec<String> = asked.split(',').map(str::to_owned).collect();
    if asked == "all" {
        let game = crate::level_session::GameData::open(dir).expect("the real install mounts");
        levels = game
            .levels()
            .iter()
            .filter(|l| l.id.starts_with(|c: char| c.is_ascii_digit()))
            .map(|l| l.id.clone())
            .collect();
    }
    if let Ok(part) = std::env::var(part)
        && let Some((i, n)) = part.split_once('/')
        && let (Ok(i), Ok(n)) = (i.parse::<usize>(), n.parse::<usize>())
    {
        levels = levels.into_iter().skip(i).step_by(n.max(1)).collect();
    }
    levels
}

/// `SS2_SWEEP_LEVEL` names levels (commas) or `all`; `SS2_SWEEP_PART=i/n` takes every n-th of them;
/// `SS2_SWEEP_SECONDS` and `SS2_SWEEP_CHAPTER_SECONDS` say how long (0 leaves the chapters out).
#[test]
fn the_campaign_sweep() {
    let Ok(dir) = ss2_testkit::game_data_dir() else {
        eprintln!("skipped: no game data");
        return;
    };
    let number = |key: &str, or: f32| {
        std::env::var(key)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let seconds: f32 = number("SS2_SWEEP_SECONDS", 10.0);
    let chapter_seconds: f32 = number("SS2_SWEEP_CHAPTER_SECONDS", 0.0);
    let seed = number("SS2_SWEEP_SEED", 1.0) as u64;
    let asked = std::env::var("SS2_SWEEP_LEVEL").unwrap_or_else(|_| "1_1_jungle".into());
    let levels = asked_levels(&dir, &asked, "SS2_SWEEP_PART");
    let mut failed = Vec::new();
    for level in &levels {
        let began = Instant::now();
        let mut seen = Seen::default();
        let mut queue: Vec<Option<String>> = vec![None];
        let mut runs = 0;
        while let Some(chapter) = queue.pop() {
            let time = if chapter.is_none() {
                seconds
            } else {
                chapter_seconds
            };
            eprintln!(
                "SWEEP {level}: {} for {time} s",
                chapter.as_deref().unwrap_or("start")
            );
            let result = catch_unwind(AssertUnwindSafe(|| {
                run(level, chapter.as_deref(), time, seed, &mut seen)
            }));
            runs += 1;
            match result {
                Ok(chapters) if chapter.is_none() && chapter_seconds > 0.0 => {
                    queue.extend(chapters.into_iter().rev().map(Some));
                }
                Ok(_) => {}
                Err(panic) => {
                    let text = panic
                        .downcast_ref::<String>()
                        .map(String::as_str)
                        .or_else(|| panic.downcast_ref::<&str>().copied())
                        .unwrap_or("?");
                    seen.broken
                        .insert(format!("{level} {chapter:?}: PANIC {text}"));
                }
            }
        }
        for line in &seen.broken {
            eprintln!("SWEEP {level}: BROKEN {line}");
        }
        for (what, how) in &seen.odd {
            eprintln!("SWEEP {level}: ODD {what}: {how}");
        }
        eprintln!(
            "SWEEP {level}: played {:?}, save compared: {}",
            seen.played, seen.compared
        );
        eprintln!(
            "SWEEP {level}: done, {runs} runs in {:.0} s, {} slow ticks {:?}",
            began.elapsed().as_secs_f32(),
            seen.slow_ticks,
            seen.slowest
        );
        failed.extend(seen.broken);
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
