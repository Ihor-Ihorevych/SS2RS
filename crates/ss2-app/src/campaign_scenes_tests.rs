//! Every camera scene of a level, watched (roadmap T09-869). The level's scripts say which camera entities they play and
//! what has to happen first ([`cues`]): this loads the level as the app does with no window, makes those things happen
//! (the player is put into the areas and onto the items the scripts wait on, enemies that have to be dead are killed,
//! anything else is given as the event it is) and follows the scene, frame by frame, from its first picture to some
//! seconds after its last. It tells what it saw and, with a folder to put them in, writes a sheet of small pictures of
//! each scene as the player sees it, HUD and all, with the second under each. A scene can also be skipped at chosen
//! moments, by the fire button; what the level is like some time later is told each time, to be compared.
//!
//! It judges nothing: somebody looks at the sheets. How to start it: `docs/SCENARIOS.md`. Needs the game data; what
//! it writes is game content and stays out of the repository.

use super::*;
use cues::{Cue, Scene};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[path = "campaign_scenes_cues.rs"]
mod cues;

/// The size of a picture on a sheet; it is drawn [`SHRINK`] times as large.
const SMALL: (u32, u32) = (240, 135);
const SHRINK: u32 = 4;
/// The bytes of a row of it.
const ROW: usize = SMALL.0 as usize * 4;
/// The strip under a picture that holds its words.
const STRIP: u32 = 16;
const COLUMNS: u32 = 5;
/// The most pictures on one sheet.
const MOST: usize = 30;
/// How long something that has to happen first, or the camera itself, is waited for, seconds of play.
const PATIENCE: f32 = 60.0;
/// The shape of the picture (the size the app takes when it has no window).
const ASPECT: f32 = 16.0 / 9.0;

/// What a run of the tool was asked for.
struct Asked {
    /// Parts of camera names; none: every scene.
    cameras: Vec<String>,
    /// Where the sheets go.
    out: Option<PathBuf>,
    /// When the scenes are skipped ([`moment`]).
    skips: Vec<String>,
    /// How long the level is followed after a scene.
    after: f32,
    /// Seconds between two pictures.
    every: f32,
    /// Seconds of a scene that are also kept as pictures of the size they were drawn in.
    stills: Vec<f32>,
}

/// The pictures of one scene so far, with the words under each.
#[derive(Default)]
struct Sheet(Vec<(String, Vec<u8>)>);

/// What the player sees now.
fn picture(d: &mut Driver) -> Option<ss2_render::ImageRgba8> {
    let (camera, _) = view(d)?;
    let renderer = d.a.renderer.as_mut()?;
    let image = renderer.render_world_with_frame_to_image(
        &camera,
        &d.a.draw_list,
        d.a.hud.frame(),
        crate::level_session::SKY,
    );
    Some(image.expect("a picture"))
}

impl Sheet {
    fn take(&mut self, d: &mut Driver, words: String) {
        if let Some(image) = picture(d) {
            self.0.push((words, shrink(&image.pixels, image.width)));
        }
    }

    fn save(mut self, renderer: &mut Renderer, to: &Path) {
        // Too many: every second one goes until they fit (the first and the last stay).
        while self.0.len() > MOST {
            let last = self.0.len() - 1;
            let mut n = 0;
            self.0.retain(|_| {
                n += 1;
                n % 2 == 1 || n > last
            });
        }
        let rows = (self.0.len() as u32).div_ceil(COLUMNS);
        let (wide, high) = (SMALL.0 * COLUMNS, (SMALL.1 + STRIP) * rows);
        let mut pixels = vec![0u8; (wide * high * 4) as usize];
        for (i, (words, picture)) in self.0.iter().enumerate() {
            let (x, y) = (
                i as u32 % COLUMNS * SMALL.0,
                i as u32 / COLUMNS * (SMALL.1 + STRIP),
            );
            let strip = strip(renderer, words);
            let (picture, _) = picture.as_chunks::<ROW>();
            let (strip, _) = strip.as_chunks::<ROW>();
            let rows = picture.iter().chain(strip.iter().take(STRIP as usize));
            for (k, row) in rows.enumerate() {
                let at = (((y + k as u32) * wide + x) * 4) as usize;
                pixels[at..at + row.len()].copy_from_slice(row);
            }
        }
        let image = ss2_render::ImageRgba8 {
            width: wide,
            height: high,
            pixels,
        };
        crate::screenshot::save_png(to, &image).expect("saved");
    }
}

/// `words` as a picture whose first rows hold them.
fn strip(renderer: &mut Renderer, words: &str) -> Vec<u8> {
    let (w, h) = (SMALL.0 * SHRINK, SMALL.1 * SHRINK);
    let canvas = crate::window_canvas(w, h).expect("a canvas");
    let zero = canvas.to_canvas(ss2_ui::Vec2 { x: 4.0, y: 2.0 });
    let end = canvas.to_canvas(ss2_ui::Vec2 { x: 4.0, y: 50.0 });
    let mut list = DrawList::default();
    list.texts.push(ss2_ui::TextRun {
        pos: zero,
        text: words.to_owned().into(),
        size: end.y - zero.y,
        color: Color([1.0, 1.0, 0.4, 1.0]),
        align: ss2_ui::TextAlign::Left,
        wrap: None,
        spans: Vec::new(),
    });
    let image = renderer
        .capture_frame(Some(&list), Color([0.0, 0.0, 0.0, 1.0]))
        .expect("words");
    shrink(&image.pixels, image.width)
}

/// Every [`SHRINK`] by [`SHRINK`] pixels become one.
fn shrink(pixels: &[u8], width: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((SMALL.0 * SMALL.1 * 4) as usize);
    for y in 0..SMALL.1 {
        for x in 0..SMALL.0 {
            for c in 0..4 {
                let mut sum = 0u32;
                for dy in 0..SHRINK {
                    for dx in 0..SHRINK {
                        let at = ((y * SHRINK + dy) * width + x * SHRINK + dx) * 4 + c;
                        sum += u32::from(pixels[at as usize]);
                    }
                }
                out.push((sum / (SHRINK * SHRINK)) as u8);
            }
        }
    }
    out
}

/// What the player looks through now, and whether it is a scene's camera.
fn view(d: &Driver) -> Option<(ss2_render_api::Camera, bool)> {
    let playing = d.playing()?;
    let mut scene = playing.cutscene;
    let shot = scene.frame(
        playing.session.gameplay(),
        playing.animation_time as f32,
        (1280.0, 720.0),
        0.1,
    );
    Some(match shot {
        Some(shot) => (shot.camera, true),
        None => (
            options::with_fov(
                playing.session.rendered_camera(ASPECT),
                ASPECT,
                d.a.game.video.fov,
            ),
            false,
        ),
    })
}

/// The characters that stand in the picture `camera` takes, near to far: how far each is and where in the picture (from
/// its left and its top, in hundredths); walls are not looked at.
fn seen(d: &Driver, camera: &ss2_render_api::Camera) -> String {
    let to_screen = camera.view_projection(ASPECT);
    let g = d.session().gameplay();
    let places = g.alive_puppets().map(|p| {
        let kind = p.params_path.as_deref().unwrap_or("?");
        let kind = kind.rsplit('/').next().unwrap_or(kind);
        let hidden = if g.is_hidden(p.entity) { " hidden" } else { "" };
        (format!("{kind}{hidden}"), p.position + Vec3::Y)
    });
    let me = ("Sam".to_owned(), d.session().feet() + Vec3::Y);
    let mut all: Vec<(f32, String)> = places
        .chain([me])
        .filter_map(|(who, at)| {
            let p = to_screen * at.extend(1.0);
            let (x, y) = (p.x / p.w * 50.0 + 50.0, 50.0 - p.y / p.w * 50.0);
            let far = at.distance(camera.position);
            let inside = (0.0..=100.0).contains(&x) && (0.0..=100.0).contains(&y);
            (p.w > 0.0 && inside && far < 80.0)
                .then(|| (far, format!("{who} {far:.0} m ({x:.0},{y:.0}) at {at:.1}")))
        })
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let words: Vec<String> = all.into_iter().take(8).map(|(_, w)| w).collect();
    words.join(", ")
}

/// The camera that is the view, by name.
fn current(d: &Driver) -> Option<String> {
    let g = d.playing()?.session.gameplay();
    let camera = g.current_camera()?.entity;
    Some(g.entity_name(camera).unwrap_or("?").to_owned())
}

/// Load `scene`'s level, as the app does with a window, at the chapter it plays in.
fn load(scene: &Scene, pictures: bool) -> Driver {
    let mut d = Driver::start_with(&scene.level, scene.chapter.as_deref(), |a, _| {
        if !pictures {
            return;
        }
        let size = (SMALL.0 * SHRINK, SMALL.1 * SHRINK);
        let Ok(mut renderer) = Renderer::new_offscreen(size) else {
            return;
        };
        // As `window_ready` does.
        renderer.set_sky_fog(a.state.settings.sky_fog);
        renderer.set_world_sampling(WorldSampling::from_quality(&a.quality, 16));
        renderer.set_view_distance(a.quality.view_distance);
        renderer.set_lod_bias(model_lod_bias(&a.quality, a.levels.vfs()));
        a.renderer = Some(renderer);
    })
    .expect("game data");
    d.refill_to_the_most();
    d
}

/// The entities `cue` can mean: those of its name, or only the one of them that stands where the level has it.
fn meant(d: &Driver, cue: &Cue) -> Vec<EntityId> {
    let g = d.session().gameplay();
    let called = |id: &EntityId| g.entity_name(*id).unwrap_or("?") == cue.object;
    let named: Vec<EntityId> = g.model().entities().into_iter().filter(called).collect();
    let there = |id: &EntityId| {
        let at = cue.at.map(Vec3::from_array);
        at.zip(g.entity_position(*id))
            .is_some_and(|(a, b)| a.distance(b) < 0.05)
    };
    let one: Vec<EntityId> = named.iter().copied().filter(there).collect();
    if one.is_empty() && cue.object != "?" {
        named
    } else {
        one
    }
}

/// Make `cue` happen; `false` when the scene's camera came before it did.
fn give(d: &mut Driver, scene: &Scene, cue: &Cue) -> bool {
    let name = format!("{}@{}", cue.event, cue.object);
    let mut objects = meant(d, cue);
    let plays = |d: &Driver| current(d).is_some_and(|c| c == scene.camera);
    // Nameless ones that hang on another entity: whatever the scripts wait for of that kind, and all of it.
    let several = objects.is_empty() && cue.object == "?";
    if several {
        let nameless = |d: &Driver| -> Vec<EntityId> {
            let g = d.session().gameplay();
            let events = g.macros().awaited_events();
            let of_kind = events.iter().filter(|(_, e)| *e == cue.event);
            of_kind
                .map(|(id, _)| *id)
                .filter(|id| g.entity_name(*id).is_none())
                .collect()
        };
        d.run_until(PATIENCE, |d| plays(d) || !nameless(d).is_empty());
        objects = nameless(d);
    }
    let is_it =
        |id: &Option<EntityId>| objects.is_empty() || id.is_some_and(|id| objects.contains(&id));
    let seen = |d: &Driver| {
        let events = d.events.iter().zip(&d.objects);
        let these = events.filter(|((_, e), id)| *e == name && is_it(id));
        if several {
            let who: std::collections::BTreeSet<_> = these.filter_map(|(_, id)| *id).collect();
            !who.is_empty() && who.len() >= objects.len()
        } else {
            these.count() >= cue.times
        }
    };
    let awaited = |d: &Driver| {
        let events = d.session().gameplay().macros().awaited_events();
        events
            .iter()
            .any(|(id, e)| *e == cue.event && is_it(&Some(*id)))
    };
    d.run_until(PATIENCE, |d| plays(d) || seen(d) || awaited(d));
    if plays(d) || d.playing().is_none() {
        return false;
    }
    if seen(d) {
        return true;
    }
    let done = |d: &Driver| plays(d) || seen(d);
    let how = match cue.event.as_str() {
        "Activated" => {
            let g = d.session().gameplay();
            let areas: Vec<Vec3> = g
                .trigger_areas()
                .filter(|(id, _)| objects.contains(id))
                .map(|(_, area)| area.position)
                .collect();
            for at in areas {
                for up in [0.0, -1.0, 2.0] {
                    if !done(d) {
                        d.teleport(at + Vec3::Y * up);
                        d.run_until(1.0, done);
                    }
                }
            }
            "walked into"
        }
        e if e.ends_with("Picked") => {
            // What a spawner makes takes a moment to be there.
            d.run_until(1.0, done);
            let g = d.session().gameplay();
            let places = objects.iter().filter_map(|id| g.entity_position(*id));
            let places: Vec<Vec3> = places.collect();
            for i in 0..60 {
                if done(d) {
                    break;
                }
                // The thing itself or its spawner, then whatever else lies near.
                let from = places.first().copied().unwrap_or(d.session().feet());
                let items = d.session().gameplay().alive_items().map(|i| i.position);
                let near = items.min_by(|a, b| a.distance(from).total_cmp(&b.distance(from)));
                if let Some(at) = places.get(i).copied().or(near) {
                    d.teleport(at + Vec3::Y * 0.3);
                }
                d.run_until(1.0, done);
            }
            "picked"
        }
        e if e.ends_with("Killed") || e == "Died" => {
            let until = d.time() + PATIENCE;
            while !done(d) && d.time() < until && d.playing().is_some() {
                d.playing_mut().session.cheat_kill_all();
                d.run_until(1.0, done);
            }
            "killed"
        }
        "Used" => "used",
        // What comes by itself: the way of a character, the end of a clip.
        _ => {
            d.run_until(PATIENCE, done);
            "waited for"
        }
    };
    if d.playing().is_none() {
        return false;
    }
    if done(d) {
        eprintln!("SCENES   t={:.1} {name}: {how}", d.time());
        return !plays(d);
    }
    let g = d.playing_mut().session.gameplay_mut();
    for _ in 0..cue.times {
        for &id in &objects {
            let event = ss2_game::triggers::GameEvent::Named {
                name: cue.event.clone(),
                object: Some(id),
            };
            g.send_event_after(event, 0.0);
        }
    }
    eprintln!("SCENES   t={:.1} {name}: GIVEN", d.time());
    d.run_until(0.2, done);
    !plays(d)
}

/// Where the player is and what he holds.
fn player(d: &Driver) -> String {
    let Some(p) = d.playing() else {
        return "no level".into();
    };
    let s = &p.session;
    format!(
        "player at {:.1} looks {:.2}, weapon {:?}, health {:.0}, {} deaths, HUD {}, chapter {:?}",
        s.feet(),
        s.camera().forward(),
        p.weapons.as_ref().and_then(PlayerWeapons::current),
        s.health(),
        s.deaths(),
        if p.hud_state.visible { "on" } else { "off" },
        s.gameplay()
            .current_chapter()
            .and_then(|c| s.gameplay().entity_name(c)),
    )
}

/// What the frames of a scene showed that no picture may catch.
#[derive(Default)]
struct Frames {
    /// Frames with a camera that shows nothing yet, so the player's own view: `(second, camera)`.
    holes: Vec<String>,
    last: Option<Vec3>,
}

/// The second of a scene of `length` that `given` names: seconds into it, seconds before its end when negative, or a
/// share of it (`50%`).
fn moment(given: &str, length: f32) -> Option<f32> {
    if let Some(share) = given.strip_suffix('%') {
        return Some(share.parse::<f32>().ok()? / 100.0 * length);
    }
    let seconds: f32 = given.parse().ok()?;
    Some(if seconds < 0.0 {
        (length + seconds).max(0.0)
    } else {
        seconds
    })
}

/// Play `scene`, skipped at `skipped` when asked, and tell it. Its length, when it was seen.
fn watch(scene: &Scene, asked: &Asked, skipped: Option<f32>) -> Option<f32> {
    let mut name = format!("{} {} {}", scene.level, scene.camera, scene.nth);
    if let Some(s) = skipped {
        let _ = write!(name, " skipped at {s:.1}");
    }
    eprintln!("SCENES ==== {name}");
    let mut d = load(scene, asked.out.is_some());
    for cue in &scene.cues {
        if !give(&mut d, scene, cue) {
            break;
        }
    }
    let here = |d: &Driver| current(d).is_some_and(|c| c == scene.camera);
    let mut before = player(&d);
    let until = d.time() + PATIENCE;
    while !here(&d) && d.time() < until && d.on_level() {
        before = player(&d);
        d.frame();
    }
    if !here(&d) {
        eprintln!("SCENES NOT SEEN {name}; {}", player(&d));
        eprintln!("SCENES last events {:?}", d.recent(12));
        return None;
    }
    let began = d.time();
    let mut told = d.events.len();
    let mut frames = Frames::default();
    let mut sheet = Sheet::default();
    let mut next = 0.0;
    let mut ended = None;
    let mut pressed = false;
    let mut stills = asked.stills.clone();
    eprintln!("SCENES began t={began:.2}, before it {before}");
    loop {
        let t = d.time() - began;
        let now = current(&d);
        match (&now, ended) {
            (Some(_), Some(_)) => {
                eprintln!("SCENES {t:.2} the view was the player's until {now:?}");
                ended = None;
            }
            (None, None) => {
                eprintln!("SCENES {t:.2} the player's view again; {}", player(&d));
                ended = Some(t);
                next = t;
            }
            _ => {}
        }
        if let Some((camera, true)) = view(&d) {
            if frames
                .last
                .is_none_or(|l| l.distance(camera.position) > 3.0)
            {
                eprintln!(
                    "SCENES {t:.2} {} from {:.1} looks {:.2} fov {:.0}",
                    now.as_deref().unwrap_or("?"),
                    camera.position,
                    camera.forward(),
                    match camera.projection {
                        Projection::Perspective { fov_y, .. } => fov_y.to_degrees(),
                        Projection::Orthographic { .. } => 0.0,
                    }
                );
            }
            frames.last = Some(camera.position);
        } else if let Some(now) = &now {
            frames.holes.push(format!("{t:.2} {now}"));
        }
        for (t, event) in &d.events[told..] {
            eprintln!("SCENES {:.2} event {event}", t - began);
        }
        told = d.events.len();
        if t >= next || (t < 0.06 && ended.is_none()) {
            if let Some((camera, true)) = view(&d) {
                eprintln!("SCENES {t:.2} in it: {}", seen(&d, &camera));
            }
            let who = now.as_deref().map_or("PLAYER", |_| "");
            sheet.take(&mut d, format!("{t:.2} {who}"));
            next = if ended.is_some_and(|e| t < e + 0.02) {
                t + 0.05
            } else {
                (t / asked.every).floor() * asked.every + asked.every
            };
        }
        if let Some(i) = stills.iter().position(|&s| t + 0.001 >= s)
            && let (Some(out), Some(image)) = (&asked.out, picture(&mut d))
        {
            let file = format!("{} at {:.2}.png", name, stills.remove(i)).replace([' ', '/'], "_");
            crate::screenshot::save_png(&out.join(file), &image).expect("saved");
        }
        if let Some(at) = skipped
            && ended.is_none()
        {
            let press = t >= at && !pressed;
            if press || pressed {
                d.set_firing(press);
            }
            pressed |= press;
        }
        if ended.is_some_and(|e| t > e + asked.after) || !d.on_level() || t > 180.0 {
            break;
        }
        d.frame();
    }
    if !frames.holes.is_empty() {
        eprintln!("SCENES HOLES {:?}", frames.holes);
    }
    eprintln!("SCENES at the end {}", player(&d));
    let mut words = String::new();
    if d.playing().is_some() {
        for (id, state) in super::starts::states(&d) {
            let _ = writeln!(
                words,
                "SCENES STATE {} {state}",
                super::starts::what(&d, id)
                    .split(" at ")
                    .next()
                    .unwrap_or("?")
            );
        }
    }
    eprint!("{words}");
    if let (Some(out), Some(mut renderer)) = (&asked.out, d.a.renderer.take()) {
        let file = name.replace([' ', '/'], "_");
        sheet.save(&mut renderer, &out.join(format!("{file}.png")));
    }
    ended
}

/// `SS2_SCENES_LEVEL` names levels (commas) or `all`; `docs/SCENARIOS.md` has the other variables.
#[test]
fn every_camera_scene() {
    let (Ok(dir), Ok(levels)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_SCENES_LEVEL"),
    ) else {
        eprintln!("skipped: no game data, or no level asked for");
        return;
    };
    // The app asks the renderer for a window at every frame, and there is none.
    ss2_core::logging::init_logging("warn,ss2_app::app::trouble=off");
    let _gpu = crate::test_frames::gpu_guard();
    // An empty one is as good as none: no picture may land in the folder the test runs in, which is the repository's.
    let given = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
    let number = |key: &str, or: f32| given(key).and_then(|v| v.parse().ok()).unwrap_or(or);
    let list = |key: &str| -> Vec<String> {
        given(key).map_or_else(Vec::new, |v| v.split(',').map(str::to_owned).collect())
    };
    let asked = Asked {
        cameras: list("SS2_SCENES_CAMERA"),
        out: given("SS2_SCENES_OUT").map(PathBuf::from),
        skips: list("SS2_SCENES_SKIP"),
        after: number("SS2_SCENES_AFTER", 4.0),
        every: number("SS2_SCENES_EVERY", 1.0).max(0.02),
        stills: list("SS2_SCENES_STILLS")
            .iter()
            .filter_map(|s| s.parse().ok())
            .collect(),
    };
    let only_list = given("SS2_SCENES_LIST").is_some();
    let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
    for level in super::sweep::asked_levels(&dir, &levels, "SS2_SCENES_PART") {
        let (scenes, unused) = cues::scenes(&game, &level);
        if !unused.is_empty() {
            eprintln!("SCENES {level}: no script starts {}", unused.join(", "));
        }
        for scene in scenes {
            let wanted =
                asked.cameras.is_empty() || asked.cameras.iter().any(|c| scene.camera.contains(c));
            if !wanted {
                continue;
            }
            eprintln!("SCENES {scene}");
            if only_list {
                continue;
            }
            let Some(length) = watch(&scene, &asked, None) else {
                continue;
            };
            for skip in asked.skips.iter().filter_map(|s| moment(s, length)) {
                watch(&scene, &asked, Some(skip));
            }
        }
    }
}
