//! The save audit (roadmap T09-875): a save is the same game, at any moment. Each level is played with no window; whenever
//! something a player does with a save comes up (a fight, a spawner at work, a camera scene, a door moving, a prop in the
//! hands, a ride, the air, the water, fire, a power-up, a weapon half way through its cycle, shots under way, a boss ...)
//! a quick save is made, loaded into **a fresh app** (the way "Continue" does it) and into **an app that is playing**
//! (the way F9 does it), and the three games are played on with the same input. What differs is printed as the path of the
//! first member that parts, and what the app keeps beside the simulation is compared too. Needs the game data and does
//! nothing without `SS2_AUDIT_LEVEL` (the method is in `docs/SCENARIOS.md`).

use super::super::save_round_trip_tests::{first_difference, mp, node_diff, seen, state};
use super::*;
use ss2_game::mechanisms::MoverState;
use ss2_game::weapon_state::WeaponState;
use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Weapon indices are below this.
const WEAPONS: u16 = 17;

/// A xorshift, as the sweep's.
struct Dice(u64);

impl Dice {
    fn new(name: &str, seed: u64) -> Self {
        let hash = name.bytes().fold(seed ^ 0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        Self(hash | 1)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// Hold or let go the key or button bound to `action`.
fn hold(app: &mut App, action: &str, pressed: bool) {
    let binding = app.controls.keys().bindings(action).iter().find_map(|b| {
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
        run_script(app, [event.into()]);
    }
}

const MOVES: [&str; 8] = [
    crate::controls::MOVE_FORWARD,
    crate::controls::MOVE_BACKWARD,
    crate::controls::MOVE_LEFT,
    crate::controls::MOVE_RIGHT,
    crate::controls::JUMP,
    crate::controls::CROUCH,
    crate::controls::FIRE,
    crate::controls::ALT_FIRE,
];

/// One half second of what a player does, decided from the dice alone: the same for every game that is given it.
struct Plan {
    keys: [bool; 8],
    pulses: [bool; 2],
    look: (f32, f32),
    weapon: u16,
}

impl Plan {
    fn draw(dice: &mut Dice) -> Self {
        let mut keys = [false; 8];
        for (i, key) in keys.iter_mut().enumerate() {
            *key = match i {
                0 => !dice.one_in(3),
                1..=3 => dice.one_in(5),
                4 | 5 => dice.one_in(6),
                6 => !dice.one_in(3),
                _ => dice.one_in(8),
            };
        }
        Self {
            keys,
            pulses: [dice.one_in(4), dice.one_in(4)],
            look: (
                dice.below(360) as f32 * std::f32::consts::PI / 180.0,
                (dice.below(41) as f32 - 20.0) * std::f32::consts::PI / 180.0,
            ),
            weapon: 1 + dice.below(u64::from(WEAPONS) - 1) as u16,
        }
    }

    /// Put it to `d` for one half second.
    fn give(&self, d: &mut Driver) {
        for (action, on) in MOVES.into_iter().zip(self.keys) {
            hold(&mut d.a, action, on);
        }
        for (action, on) in [crate::controls::USE, crate::controls::GRENADE]
            .into_iter()
            .zip(self.pulses)
        {
            if on {
                hold(&mut d.a, action, true);
                d.frame();
                hold(&mut d.a, action, false);
            }
        }
        if d.on_level() {
            let eye = d.playing_mut().session.camera().position;
            let (yaw, pitch) = self.look;
            let toward = Vec3::new(
                yaw.sin() * pitch.cos(),
                pitch.sin(),
                -yaw.cos() * pitch.cos(),
            );
            d.playing_mut().session.look_at(eye + toward * 10.0);
            d.a.request_weapon_switch(SwitchRequest::Index(self.weapon));
        }
    }
}

fn let_go(d: &mut Driver) {
    for action in MOVES {
        hold(&mut d.a, action, false);
    }
    d.a.controls.release_all();
}

/// Every weapon and its ammunition, as the sweep gives them.
fn arm(d: &mut Driver) {
    super::sweep::give_everything(d);
}

/// Play on `d` for `seconds` on `plan`, half a second at a time, every game the same.
fn play_plan(drivers: &mut [&mut Driver], dice: &mut Dice, seconds: f32) {
    play_plan_looking(drivers, dice, seconds, |_| {});
}

/// [`play_plan`], `each` being called after every tenth of a second with the games.
fn play_plan_looking(
    drivers: &mut [&mut Driver],
    dice: &mut Dice,
    seconds: f32,
    mut each: impl FnMut(&mut [&mut Driver]),
) {
    let steps = (seconds * 2.0) as u32;
    for _ in 0..steps {
        let plan = Plan::draw(dice);
        for d in drivers.iter_mut() {
            plan.give(d);
        }
        for frame in 0..30 {
            for d in drivers.iter_mut() {
                d.frame();
            }
            if frame % 6 == 5 {
                each(drivers);
            }
        }
    }
}

/// What is happening in `d`'s game that a save might have left out a part of.
fn features(d: &mut Driver) -> Vec<&'static str> {
    let said = d.a.hud.said_text();
    let Some(p) = d.playing() else {
        return Vec::new();
    };
    let s = &p.session;
    let g = s.gameplay();
    let mut f = Vec::new();
    if g.alive_puppets().count() >= 3 {
        f.push("a fight");
    }
    if g.running_spawner_count() > 0 {
        f.push("a spawner at work");
    }
    if g.current_camera().is_some() {
        f.push("a camera scene");
    }
    if g.doors().any(|(_, door)| {
        matches!(
            door.state,
            ss2_game::mechanisms::DoorState::Opening | ss2_game::mechanisms::DoorState::Closing
        )
    }) {
        f.push("a door moving");
    }
    if g.movers().any(|(_, m)| m.state == MoverState::Moving) {
        f.push("a mover moving");
    }
    if s.hands_busy() {
        f.push("a prop in the hands");
    }
    if s.riding().is_some() {
        f.push("a ride");
    }
    if !s.grounded() {
        f.push("in the air");
    }
    if s.air_bar().is_some() {
        f.push("under water");
    }
    if !s.burning_puppets().is_empty() {
        f.push("enemies on fire");
    }
    if !s.active_power_ups().is_empty() {
        f.push("a power-up");
    }
    if let Some(w) = &p.weapons {
        if w.is_switching() {
            f.push("a weapon being switched");
        }
        if w.left_weapon().is_some() {
            f.push("a combo pair");
        }
        if let Some(m) = w.machine()
            && matches!(
                m.state(),
                WeaponState::Reload | WeaponState::Charging | WeaponState::SpinFiring
            )
        {
            f.push("a weapon half way through its cycle");
        }
    }
    if !s.projectiles().is_empty() {
        f.push("shots under way");
    }
    if g.corpses().count() > 0 {
        f.push("a corpse");
    }
    if let Some((_, health)) = g.boss_bar() {
        f.push("a boss");
        if health < 0.7 {
            f.push("a boss half dead");
        }
    }
    if g.timer_bar().is_some() {
        f.push("a script's timer");
    }
    if said.starts_with("Some((") {
        f.push("a line being said");
    }
    f
}

/// What the app keeps beside the simulation: `true` for what a player would notice if it differed, `false` for numbers
/// that only say how it is going.
fn outside(d: &mut Driver) -> Vec<(&'static str, bool, String)> {
    let said = d.a.hud.said_text();
    let difficulty = format!("{:?}", d.a.game.gameplay.difficulty);
    let Some(Phase::Playing(p)) = &d.a.phase else {
        return Vec::new();
    };
    let g = p.session.gameplay();
    let camera = p.session.rendered_camera(16.0 / 9.0);
    vec![
        // A loaded game says the rest of a conversation again after its own "Game loaded": judged by `said_again`.
        ("what the HUD says", false, said),
        (
            "objectives",
            true,
            format!(
                "{:?}",
                crate::app::netricsa::objective_lines(g, d.a.hud.strings())
            ),
        ),
        ("crosshair", true, format!("{:?}", p.hud_state.crosshair)),
        (
            "camera",
            true,
            format!("{:?} {:?}", camera.position, camera.forward()),
        ),
        ("camera scene", true, format!("{:?}", g.current_camera())),
        (
            "scope zoomed",
            true,
            format!(
                "{}",
                p.sniper_zoom.as_ref().is_some_and(SniperZoom::is_zoomed)
            ),
        ),
        (
            "looping sounds",
            true,
            format!("{:?}", g.looping_static_sounds()),
        ),
        ("difficulty", true, difficulty),
        (
            "what the player carries to the next level",
            true,
            format!("{:?}", carry_from_playing(p)),
        ),
        ("debris pieces", true, p.debris.pieces().len().to_string()),
        (
            "exit taken, the end",
            true,
            format!("{} {}", p.exit_taken, p.the_end),
        ),
        (
            "particles alive (a fresh game has fewer)",
            false,
            p.particles
                .as_ref()
                .map_or(0, LevelParticles::live_particles)
                .to_string(),
        ),
        (
            "the clock of animated models",
            false,
            format!("{:.2}", p.animation_time),
        ),
    ]
}

/// The differences of the games `a` and `b`, as lines; the first part says what kind.
fn differences(a: &mut Driver, b: &mut Driver, immediate: bool) -> Vec<String> {
    let (x, weapons_x) = state(&mut a.a);
    let (y, weapons_y) = state(&mut b.a);
    let mut lines = Vec::new();
    if x != y {
        let mut out = Vec::new();
        node_diff("", &mp(&x, &mut 0), &mp(&y, &mut 0), &mut out);
        if out.is_empty() {
            out.push(first_difference(&x, &y));
        }
        // The lines of a conversation a load says again wait in the queue (T09-875): judged by `said_again`.
        lines.extend(
            out.into_iter()
                .filter(|l| !l.contains(r#""flow"."messages""#))
                .map(|l| format!("state{l}")),
        );
    }
    if weapons_x != weapons_y {
        let from = weapons_x
            .bytes()
            .zip(weapons_y.bytes())
            .position(|(p, q)| p != q)
            .unwrap_or(0)
            .saturating_sub(60);
        let cut = |s: &str| s.chars().skip(from).take(160).collect::<String>();
        lines.push(format!(
            "weapons: {} | {}",
            cut(&weapons_x),
            cut(&weapons_y)
        ));
    }
    for ((what, from_a), (_, from_b)) in seen(&mut a.a).into_iter().zip(seen(&mut b.a)) {
        if from_a != from_b {
            lines.push(format!("seen {what}: {from_a} | {from_b}"));
        }
    }
    for ((what, noticed, from_a), (_, _, from_b)) in outside(a).into_iter().zip(outside(b)) {
        // The crosshair is made from the first frame after a load.
        if from_a != from_b && !(immediate && what == "crosshair") {
            let kind = if noticed { "outside" } else { "info" };
            lines.push(format!("{kind} {what}: {from_a} | {from_b}"));
        }
    }
    lines
}

/// A game made as "Continue" on the main menu makes it: an app with no level, given the save.
fn fresh(save: &Path, folder: &Path) -> Option<(Driver, f32)> {
    let dir = ss2_testkit::game_data_dir().ok()?;
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    let mut a = App::new(
        Settings::for_platform(ss2_core::settings::PlatformClass::current()),
        None,
        None,
        None,
        Levels::new(Some(game)),
    );
    a.save_dir = Some(folder.to_path_buf());
    a.game.video.max_fps = 0;
    if pictures_into().is_some() {
        let _guard = crate::test_frames::gpu_guard();
        a.renderer = Renderer::new_offscreen((640, 360)).ok();
    }
    let mut d = Driver {
        a,
        frames: 0,
        events: Vec::new(),
        objects: Vec::new(),
        firing: false,
        walking: false,
        keep_out: &[],
        continues: 0,
        refill: (100.0, 100.0),
        top_up: true,
        pictures: None,
        door_log: None,
    };
    let began = Instant::now();
    d.a.load_save(Some(save.to_path_buf()))
        .map_err(|e| eprintln!("AUDIT: the fresh app cannot load: {e}"))
        .ok()?;
    d.until_loaded();
    Some((d, began.elapsed().as_secs_f32()))
}

/// The line on show in what `said_text` says, without the boss's bar.
fn line_of(said: &str) -> &str {
    said.split(" boss ").next().unwrap_or(said)
}

/// A number that tells the moments of a picture's name apart.
fn passed_name(when: &str) -> usize {
    when.bytes().map(usize::from).sum::<usize>() % 1000
}

/// Where the pictures of what a player sees go (`SS2_AUDIT_PICTURES`); never in the repository.
fn pictures_into() -> Option<std::path::PathBuf> {
    std::env::var_os("SS2_AUDIT_PICTURES").map(Into::into)
}

/// A renderer with no window for `d`, when pictures are asked for.
fn see(d: &mut Driver) {
    if pictures_into().is_some() && d.a.renderer.is_none() {
        let _guard = crate::test_frames::gpu_guard();
        d.a.renderer = Renderer::new_offscreen((640, 360)).ok();
    }
}

/// What the player of `d` sees now (no HUD): the level's own upload and the entities, once the entry is over.
fn shot(d: &mut Driver) -> Option<ss2_render::ImageRgba8> {
    d.a.renderer.as_ref()?;
    for _ in 0..900 {
        if d.playing().is_some_and(|p| p.entry.is_none()) {
            break;
        }
        d.frame();
    }
    // The first frame uploads what is new, the second poses it.
    d.frame();
    d.frame();
    let _guard = crate::test_frames::gpu_guard();
    let camera = d.playing()?.session.rendered_camera(16.0 / 9.0);
    d.a.renderer
        .as_mut()?
        .render_world_to_image(&camera, None, crate::level_session::SKY)
        .ok()
}

/// How much of the picture differs, with where (the box of the differing pixels): `None` when they are the same.
fn picture_difference(x: &ss2_render::ImageRgba8, y: &ss2_render::ImageRgba8) -> Option<String> {
    if (x.width, x.height) != (y.width, y.height) {
        return Some("another size".into());
    }
    let (mut count, mut lo, mut hi) = (0u32, (u32::MAX, u32::MAX), (0u32, 0u32));
    for (i, (p, q)) in x.pixels.chunks(4).zip(y.pixels.chunks(4)).enumerate() {
        // A little noise of the graphics card is not a difference.
        if p.iter().zip(q).any(|(a, b)| a.abs_diff(*b) > 6) {
            let (px, py) = (i as u32 % x.width, i as u32 / x.width);
            count += 1;
            lo = (lo.0.min(px), lo.1.min(py));
            hi = (hi.0.max(px), hi.1.max(py));
        }
    }
    (count > 0).then(|| {
        format!(
            "{count} of {} pixels differ ({:.2} %), inside x {}..{} y {}..{}",
            x.width * x.height,
            f64::from(count) * 100.0 / f64::from(x.width * x.height),
            lo.0,
            hi.0,
            lo.1,
            hi.1
        )
    })
}

#[derive(Default)]
struct Totals {
    /// `(level, moment, bytes, ms the frame spent, ms until written, ms to load into a fresh app, ms into a running one)`
    costs: Vec<(String, String, u64, f32, f32, f32, f32)>,
    /// Moments compared, and how many differed.
    compared: u32,
    differed: u32,
}

/// One moment: `a`'s game is saved, loaded into a fresh app and into `running`, and all three are played on.
#[expect(
    clippy::too_many_arguments,
    reason = "a test tool; every one is a different thing"
)]
fn moment(
    level: &str,
    what: &str,
    a: &mut Driver,
    running: &mut Driver,
    seed: u64,
    seconds: f32,
    finish: bool,
    totals: &mut Totals,
) {
    let tag = format!("AUDIT {level} [{what}] at {:.1} s", a.time());
    if !a.on_level() || !a.session().vitals().is_alive() {
        eprintln!("{tag}: no save now (dead or the level is over)");
        return;
    }
    let_go(a);
    // The mouse and the keys are not the game's state; two frames let what they held back go.
    a.frame();
    a.frame();
    let folder = tempfile::tempdir().expect("a folder");
    a.a.save_dir = Some(folder.path().to_path_buf());
    // What was being said: a loaded game has to say it again.
    let line_at_save =
        Some(line_of(&a.a.hud.said_text()).to_owned()).filter(|t| t.starts_with("Some(("));
    let began = Instant::now();
    a.a.quick_save();
    let frame_ms = began.elapsed().as_secs_f32() * 1e3;
    crate::save_writer::flush();
    let written_ms = began.elapsed().as_secs_f32() * 1e3;
    let file = folder.path().join(crate::app::saves::QUICK_SAVE);
    if !file.is_file() {
        eprintln!("{tag}: the quick save was refused");
        return;
    }
    let bytes = std::fs::metadata(&file).map_or(0, |m| m.len());
    see(running);
    let Some((mut b, fresh_s)) = fresh(&file, folder.path()) else {
        eprintln!("{tag}: BROKEN a fresh app does not load it");
        totals.differed += 1;
        return;
    };
    let began = Instant::now();
    if let Err(e) = running.a.load_save(Some(file.clone())) {
        eprintln!("{tag}: BROKEN the running app does not load it: {e}");
        totals.differed += 1;
        return;
    }
    running.until_loaded();
    let running_s = began.elapsed().as_secs_f32();
    totals.costs.push((
        level.to_string(),
        what.to_string(),
        bytes,
        frame_ms,
        written_ms,
        fresh_s * 1e3,
        running_s * 1e3,
    ));
    totals.compared += 1;
    let any = std::cell::Cell::new(false);
    let report = |when: &str, name: &str, one: &mut Driver, two: &mut Driver| {
        let lines = differences(one, two, when == "after the load");
        let info = std::env::var_os("SS2_AUDIT_INFO").is_some();
        let lines: Vec<String> = lines
            .into_iter()
            .filter(|l| info || !l.starts_with("info "))
            .collect();
        if lines.iter().any(|l| !l.starts_with("info ")) {
            any.set(true);
            eprintln!("{tag}: DIFF {name} {when}:");
            let shown = std::env::var("SS2_AUDIT_LINES")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(14);
            for line in lines.iter().take(shown) {
                eprintln!("    {line}");
            }
        }
    };
    // Proof that the compare sees a member that is missing: one of the loaded games is made one point healthier.
    if std::env::var_os("SS2_AUDIT_BREAK").is_some() {
        let (h, ar) = (b.session().health(), b.session().armor());
        b.playing_mut().session.set_vitals(h + 1.0, ar);
    }
    report("after the load", "fresh", a, &mut b);
    report("after the load", "running", a, running);
    let look = |when: &str, a: &mut Driver, b: &mut Driver, running: &mut Driver| {
        let Some(out) = pictures_into() else {
            return;
        };
        let (x, y, z) = (shot(a), shot(b), shot(running));
        let (Some(x), Some(y), Some(z)) = (x, y, z) else {
            eprintln!("{tag}: no picture {when}");
            return;
        };
        let name = |what: &str| {
            out.join(format!(
                "{level}_{}_{}.png",
                tag.len() + passed_name(when),
                what
            ))
        };
        for (what, other) in [("fresh", &y), ("running", &z)] {
            if let Some(how) = picture_difference(&x, other) {
                eprintln!("{tag}: PICTURE {what} {when}: {how}");
                let _ = crate::screenshot::save_png(&name("original"), &x);
                let _ = crate::screenshot::save_png(&name(what), other);
            }
        }
    };
    look("after the load", a, &mut b, running);
    let mut dice = Dice::new(level, seed);
    let mut said_again: BTreeSet<&str> = BTreeSet::new();
    let mut passed = 0.0;
    for part in [1.0, 1.5, seconds - 2.5] {
        if part <= 0.0 {
            continue;
        }
        play_plan_looking(
            &mut [&mut *a, &mut b, &mut *running],
            &mut dice,
            part,
            |games| {
                // Sampled often: the line comes after the app's own "Game loaded" and stays for a few seconds.
                if let Some(line) = &line_at_save {
                    for (name, game) in [("fresh", 1), ("running", 2)] {
                        if line_of(&games[game].a.hud.said_text()) == line {
                            said_again.insert(name);
                        }
                    }
                }
            },
        );
        passed += part;
        let when = format!("after {passed:.1} s more");
        if !a.on_level() || !b.on_level() || !running.on_level() {
            eprintln!("{tag}: a game left the level {when}");
            break;
        }
        report(&when, "fresh", a, &mut b);
        report(&when, "running", a, running);
    }
    if let Some(line) = &line_at_save {
        for name in ["fresh", "running"] {
            // The line may have run out in the original too, or be replaced by the next one of the conversation.
            if !said_again.contains(name) {
                any.set(true);
                eprintln!("{tag}: DIFF {name}: the line that was on is not said again: {line}");
            }
        }
        if said_again.len() == 2 {
            eprintln!("{tag}: the conversation is said again ({line})");
        }
    }
    look("after 5 s", a, &mut b, running);
    if finish && a.on_level() && b.on_level() && running.on_level() {
        // A death goes back to the chapter's start, the same from a loaded game.
        for d in [&mut *a, &mut b, &mut *running] {
            let_go(d);
            d.playing_mut().session.set_respawn_on_fire(false);
            d.a.continue_after_game_over();
            d.a.capture_cursor(false);
        }
        play_plan(&mut [&mut *a, &mut b, &mut *running], &mut dice, 2.0);
        report("after a return to the chapter's start", "fresh", a, &mut b);
        report(
            "after a return to the chapter's start",
            "running",
            a,
            running,
        );
        // "Restart Level" (the quick restart of T02-049): all three begin the level again.
        for d in [&mut *a, &mut b, &mut *running] {
            d.a.restart_level();
            d.until_loaded();
            arm(d);
        }
        play_plan(&mut [&mut *a, &mut b, &mut *running], &mut dice, 2.0);
        report("after Restart Level", "fresh", a, &mut b);
        report("after Restart Level", "running", a, running);
    }
    let_go(a);
    let_go(running);
    if any.get() {
        totals.differed += 1;
    } else {
        eprintln!(
            "{tag}: same ({bytes} bytes, {frame_ms:.1} ms on the frame, {written_ms:.1} ms written, loaded in {:.0} ms fresh, {:.0} ms running)",
            fresh_s * 1e3,
            running_s * 1e3
        );
    }
}

/// The level `level` (from `chapter`) played for `play` seconds; moments of it compared.
fn audit(
    level: &str,
    chapter: Option<&str>,
    play: f32,
    most: usize,
    seed: u64,
    totals: &mut Totals,
) -> Vec<String> {
    let mut a = Driver::start_at(level, chapter).expect("game data");
    a.a.game.video.max_fps = 0;
    let Some(mut running) = Driver::start_at(level, None) else {
        return Vec::new();
    };
    running.a.game.video.max_fps = 0;
    let chapters: Vec<String> = {
        let g = a.session().gameplay();
        g.chapter_chain()
            .into_iter()
            .skip(1)
            .filter_map(|id| g.entity_name(id).map(str::to_owned))
            .collect()
    };
    let name = chapter.map_or_else(|| level.to_owned(), |c| format!("{level}/{c}"));
    let mut dice = Dice::new(&name, seed);
    let mut other = Dice::new(&name, seed + 7);
    see(&mut a);
    see(&mut running);
    arm(&mut a);
    arm(&mut running);
    // The running app plays something else first: another place, another time.
    play_plan(&mut [&mut running], &mut other, 4.0);
    // The first moment: where the game has just begun.
    moment(
        level,
        "the start",
        &mut a,
        &mut running,
        seed,
        5.0,
        false,
        totals,
    );
    let mut had: BTreeSet<&'static str> = BTreeSet::new();
    let mut taken = 1;
    let mut last = a.time();
    let end = a.time() + play;
    while a.on_level() && a.time() < end && taken < most {
        let plan = Plan::draw(&mut dice);
        plan.give(&mut a);
        // The nearest enemy is looked at now and then, as a player does.
        if dice.one_in(2) && a.on_level() {
            let feet = a.session().feet();
            let nearest = a
                .session()
                .gameplay()
                .alive_puppets()
                .map(|p| p.position)
                .filter(|at| at.distance(feet) < 60.0)
                .min_by(|x, y| x.distance(feet).total_cmp(&y.distance(feet)));
            if let Some(at) = nearest {
                a.playing_mut().session.look_at(at);
            }
        }
        if dice.one_in(6) {
            arm(&mut a);
        }
        // A ride is boarded now and then.
        if dice.one_in(40) && a.on_level() {
            let g = a.session().gameplay();
            let feet = a.session().feet();
            let ride = g
                .rides()
                .filter_map(|id| g.entity_position(id))
                .min_by(|x, y| x.distance(feet).total_cmp(&y.distance(feet)));
            if let Some(at) = ride {
                a.teleport(at + Vec3::new(1.5, 0.5, 0.0));
                a.frame();
                if a.on_level() {
                    a.playing_mut().session.look_at(at);
                }
                hold(&mut a.a, crate::controls::USE, true);
                a.frame();
                hold(&mut a.a, crate::controls::USE, false);
            }
        }
        for _ in 0..30 {
            if !a.frame() {
                break;
            }
            if a.time() - last < 4.0 || !a.on_level() {
                continue;
            }
            // A boss is hurt half way, to have a boss half dead.
            let boss = a.session().gameplay().boss().map(|(id, _)| id);
            let fresh_boss = a
                .session()
                .gameplay()
                .boss_bar()
                .is_some_and(|(_, h)| h > 0.7);
            if let Some(id) = boss
                && fresh_boss
                && !had.contains("a boss half dead")
                && let Some(p) = a.playing_mut().session.gameplay_mut().puppet_mut(id)
            {
                p.health = p.max_health * 0.45;
            }
            let common = [
                "a weapon being switched",
                "in the air",
                "shots under way",
                "a fight",
            ];
            let now: Vec<&'static str> = features(&mut a)
                .into_iter()
                .filter(|f| !had.contains(f))
                .collect();
            // What every level has is taken once, and only when nothing rarer is there.
            let rare = now.iter().any(|f| !common.contains(f));
            let now: Vec<&'static str> = now
                .into_iter()
                .filter(|f| rare != common.contains(f) || (!rare && had.len() < 2))
                .collect();
            if let Some(first) = now.first().copied() {
                had.extend(now.iter().copied());
                last = a.time();
                taken += 1;
                moment(
                    level,
                    &now.join(", "),
                    &mut a,
                    &mut running,
                    seed + taken as u64,
                    5.0,
                    false,
                    totals,
                );
                let _ = first;
                break;
            }
        }
    }
    // The last: after it a death and the level's restart are compared too.
    if a.on_level() {
        arm(&mut a);
        moment(
            level,
            "the end of the play, then a death and a restart",
            &mut a,
            &mut running,
            seed + 99,
            5.0,
            true,
            totals,
        );
    }
    eprintln!(
        "AUDIT {name}: moments seen {:?}",
        had.iter().collect::<Vec<_>>()
    );
    chapters
}

/// `SS2_AUDIT_LEVEL` names levels (commas) or `all`; `SS2_AUDIT_PART=i/n` every n-th of them; `SS2_AUDIT_SECONDS` how long each
/// is played looking for moments (60); `SS2_AUDIT_MOMENTS` the most moments per level (6); `SS2_AUDIT_CHAPTERS=1` also starts
/// each later chapter and takes its start; `SS2_AUDIT_SEED`.
#[test]
fn the_save_audit() {
    let Ok(dir) = ss2_testkit::game_data_dir() else {
        eprintln!("skipped: no game data");
        return;
    };
    let Ok(asked) = std::env::var("SS2_AUDIT_LEVEL") else {
        return;
    };
    let number = |key: &str, or: f32| {
        std::env::var(key)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let play = number("SS2_AUDIT_SECONDS", 60.0);
    let most = number("SS2_AUDIT_MOMENTS", 6.0) as usize;
    let seed = number("SS2_AUDIT_SEED", 1.0) as u64;
    let with_chapters = number("SS2_AUDIT_CHAPTERS", 0.0) > 0.0;
    let levels = super::sweep::asked_levels(&dir, &asked, "SS2_AUDIT_PART");
    let mut totals = Totals::default();
    let mut broken = Vec::new();
    for level in &levels {
        let began = Instant::now();
        let mut queue: Vec<Option<String>> = vec![None];
        while let Some(chapter) = queue.pop() {
            eprintln!(
                "AUDIT {level}: {}",
                chapter.as_deref().unwrap_or("from the start")
            );
            let result = catch_unwind(AssertUnwindSafe(|| {
                let (play, most) = if chapter.is_some() {
                    (play.min(20.0), most.min(3))
                } else {
                    (play, most)
                };
                audit(level, chapter.as_deref(), play, most, seed, &mut totals)
            }));
            match result {
                Ok(chapters) if chapter.is_none() && with_chapters => {
                    queue.extend(chapters.into_iter().rev().map(Some));
                }
                Ok(_) => {}
                Err(panic) => {
                    let text = panic
                        .downcast_ref::<String>()
                        .map(String::as_str)
                        .or_else(|| panic.downcast_ref::<&str>().copied())
                        .unwrap_or("?");
                    eprintln!("AUDIT {level}: PANIC {text}");
                    broken.push(format!("{level} {chapter:?}: {text}"));
                }
            }
        }
        eprintln!(
            "AUDIT {level}: done in {:.0} s",
            began.elapsed().as_secs_f32()
        );
    }
    let mut heaviest = totals.costs.clone();
    heaviest.sort_by_key(|x| std::cmp::Reverse(x.2));
    eprintln!(
        "AUDIT: {} moments compared, {} differed",
        totals.compared, totals.differed
    );
    for (level, what, bytes, frame, written, fresh, running) in heaviest.iter().take(10) {
        eprintln!(
            "AUDIT cost {level} [{what}]: {bytes} bytes, {frame:.1} ms on the frame, {written:.1} ms written, {fresh:.0} ms to load fresh, {running:.0} ms into a running app"
        );
    }
    assert!(broken.is_empty(), "{broken:#?}");
}
