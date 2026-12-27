//! Campaign levels played start to end through the app's own loop (roadmap T09-027): a scripted
//! player goes to each place a level's scripts wait on and does what they wait for, until the
//! level asks for the next one and the app loads it.
//!
//! What the player is given that a real one is not: **it cannot die** (health and armour are
//! refilled every frame), **it teleports** between the places, and it carries **the minigun with
//! its ammunition**. It never calls a script, a spawner or a door: progress is only ever made by
//! standing somewhere, walking, picking up, using and shooting. `1_3_village` is played without
//! the teleport.

use super::*;
use ss2_core::math::Vec3;
use ss2_game::mechanisms::DoorState;
use ss2_game::rides::RideKind;
use ss2_game::weapon_data::{self, AmmoKind};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_physics::spatial::Layers;
use ss2_platform_api::run_script;
use ss2_sim::EntityId;
use std::time::Instant;

#[path = "boss_tests.rs"]
mod bosses;

#[path = "boss_pyramid_tests.rs"]
mod pyramid;

#[path = "boss_full_tests.rs"]
mod boss_full;

#[path = "boss_fights_tests.rs"]
mod boss_fights;

#[path = "campaign_city_tests.rs"]
mod city;

#[path = "campaign_answers_tests.rs"]
mod answers;

#[path = "campaign_auto_tests.rs"]
mod auto;

#[path = "campaign_endings_tests.rs"]
mod endings;

#[path = "campaign_heard_tests.rs"]
mod heard;

#[path = "campaign_starts_tests.rs"]
mod starts;

#[path = "campaign_arrive_tests.rs"]
mod arrive;

#[path = "campaign_behind_tests.rs"]
mod behind;

#[path = "campaign_guest_tests.rs"]
mod guest;

#[path = "campaign_stuck_tests.rs"]
mod stuck;

#[path = "campaign_doors_tests.rs"]
mod doors;

#[path = "campaign_scenes_tests.rs"]
mod scenes;

#[path = "campaign_sweep_tests.rs"]
mod sweep;
pub(super) use sweep::asked_levels;

#[path = "reckless_tests.rs"]
mod reckless;

#[path = "save_audit_tests.rs"]
mod audit;

#[path = "pace_tests.rs"]
mod pace;

#[path = "campaign_rides_tests.rs"]
mod rides;

const DT: Duration = Duration::from_nanos(16_666_667);
/// When a door was first seen unlocked and first not shut, and what it is (T07-099).
type DoorSeen = (Option<f32>, Option<f32>, String);
/// The minigun: the weapon the player is given to kill what the level waits to be killed.
const MINIGUN: u16 = 5;

struct Driver {
    a: App,
    frames: u64,
    /// Seconds of play, `(time, "Event@Object")`: every named event the scripts were given.
    events: Vec<(f32, String)>,
    /// The object of each of [`Self::events`].
    objects: Vec<Option<EntityId>>,
    firing: bool,
    walking: bool,
    /// Trigger areas, by name, that [`Self::kill`] does not shoot from: ones that move the level
    /// on although what is being fought is not dead yet.
    keep_out: &'static [&'static str],
    /// How often a game over was answered with "Continue".
    continues: u32,
    /// The health and armour given back before every frame ([`Self::frame`]).
    refill: (f32, f32),
    /// Whether [`Self::refill`] is given at all (T09-877: a pilot is hurt as a player is).
    top_up: bool,
    /// Only with `SS2_FRAMES_OUT`: where pictures go, and the renderer that draws them.
    pictures: Option<(std::path::PathBuf, Option<Renderer>)>,
    /// With `Some` (T07-099): for each door, when it was first seen unlocked (a script ran) and when it was first seen open.
    door_log: Option<std::collections::BTreeMap<EntityId, DoorSeen>>,
}

impl Driver {
    /// An app on the real install playing `level`; `None` without game data.
    fn start(level: &str) -> Option<Self> {
        Self::start_at(level, None)
    }

    /// An app on the real install playing `level` from its chapter called `chapter` (the app's
    /// `--chapter`), or from its first; `None` without game data.
    fn start_at(level: &str, chapter: Option<&str>) -> Option<Self> {
        Self::start_with(level, chapter, |_, _| {})
    }

    /// [`Self::start_at`], the app made ready by `with` before it loads the level.
    fn start_with(
        level: &str,
        chapter: Option<&str>,
        with: impl FnOnce(&mut App, std::sync::Arc<dyn ss2_vfs::Vfs>),
    ) -> Option<Self> {
        let dir = ss2_testkit::game_data_dir().ok()?;
        let game = crate::level_session::GameData::open(&dir).expect("the real install mounts");
        let files = game.shared_vfs();
        let mut a = App::new(
            Settings::for_platform(ss2_core::settings::PlatformClass::current()),
            None,
            None,
            None,
            Levels::new(Some(game)),
        );
        with(&mut a, files);
        a.start_level = Some(level.to_string());
        a.start_chapter = chapter.map(str::to_string);
        let mut driver = Self {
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
            pictures: std::env::var_os("SS2_FRAMES_OUT").map(|d| (d.into(), None)),
            door_log: None,
        };
        driver.until_loaded();
        Some(driver)
    }

    /// Run frames until a level is loaded and being played (loading takes real time on its
    /// own thread), then switch the event log on.
    fn until_loaded(&mut self) {
        let until = Instant::now() + Duration::from_secs(180);
        while !self.a.is_playing() {
            assert!(Instant::now() < until, "the level never finished loading");
            // A zero time step (asked for outright: `run_script` frames always let time pass): the
            // clock of the level must not run while it loads.
            let _ = self.a.frame(&FrameInfo {
                index: self.frames,
                delta: Duration::ZERO,
            });
            std::thread::sleep(Duration::from_millis(5));
        }
        let gameplay = self.playing_mut().session.gameplay_mut();
        gameplay.set_event_log(true);
        // As the running app does once it has drawn the doors (this driver draws nothing): a
        // closed door stops the player (T09-178).
        gameplay.set_door_collision(true);
        // No one presses fire for this driver: a death respawns at once (T10-020b).
        self.playing_mut().session.set_respawn_on_fire(false);
    }

    /// The doors as the app has them once it has drawn them: the hulls, the open clip and the detection box of each door's model
    /// (T07-099; [`Self::until_loaded`] alone leaves the 1.6 m ball and the doorway slab).
    fn solid_doors(&mut self) {
        let levels = self.a.levels.clone();
        if let Some(vfs) = levels.vfs() {
            crate::door_render::make_solid(vfs, self.playing_mut().session.gameplay_mut());
        }
    }

    fn playing(&self) -> Option<&Playing> {
        match &self.a.phase {
            Some(Phase::Playing(p)) => Some(p),
            _ => None,
        }
    }

    /// Whether there is a level to move about in: not once its exit is taken (the statistics
    /// are up) or it is gone. A loop that only walks ends on this: walking then runs no frame.
    fn on_level(&self) -> bool {
        self.playing().is_some() && self.a.level_end.is_none()
    }

    fn playing_mut(&mut self) -> &mut Playing {
        match &mut self.a.phase {
            Some(Phase::Playing(p)) => p,
            _ => panic!("not playing"),
        }
    }

    fn session(&self) -> &PlaySession {
        &self.playing().expect("playing").session
    }

    /// Give the player the most health and armour there is before every frame, not 100 of each:
    /// what a boss's single hit takes (Kwongo's rock, 300) then never kills. A death would put
    /// the level back to the start of its chapter (T09-209), the boss's fight with it.
    fn refill_to_the_most(&mut self) {
        self.refill = (ss2_game::player::MAX_HEALTH, ss2_game::player::MAX_ARMOR);
    }

    fn time(&self) -> f32 {
        self.frames as f32 * DT.as_secs_f32()
    }

    /// One frame of play, the player kept alive. `false` once the level is no longer played.
    fn frame(&mut self) -> bool {
        // T10-020b: a level's statistics are read and left, one frame after they came up: the
        // frame that takes the exit still has its events to give and its level to be read.
        if self.a.level_end.is_some() {
            if let Some(p) = self.playing() {
                eprintln!(
                    "level end at {:.1} s of drive: {:?}",
                    self.time(),
                    p.session.level_statistics(0)
                );
                eprintln!("unsupported: {}", self.unsupported());
            }
            self.a.dispatch(UiInput::Nav(NavInput::Activate));
        }
        if self.playing().is_none() {
            return false;
        }
        let (health, armor) = self.refill;
        // T08-121: the top-up is for the living: a player who lies dead and waits for the fire key stays dead (it used
        // to give him full health again, so the host's bot saw himself alive, never pressed fire and stayed on foot for
        // good: a fault of this tool, found in the Pyramid fight).
        if self.top_up && self.playing().is_some_and(|p| p.session.health() > 0.0) {
            self.playing_mut().session.set_vitals(health, armor);
        }
        let before = self
            .playing()
            .map(|p| (p.session.deaths(), p.session.feet()));
        self.frames += 1;
        let _ = self.a.frame(&FrameInfo {
            index: self.frames,
            delta: DT,
        });

        // `SS2_AUTO_WATCH`: every frame a puppet is in the air its place, fall speed and what it was doing (T09-662).
        if std::env::var_os("SS2_AUTO_WATCH").is_some()
            && let Some(p) = self.playing()
        {
            for puppet in p.session.gameplay().alive_puppets() {
                if let ss2_game::ground::Footing::Falling { speed, peak } = puppet.ground.footing()
                {
                    eprintln!(
                        "WATCH t={:.2} {:?} at {:?} speed {speed:.1} peak {peak:.1} ai {:?} health {} refusal {:?}",
                        self.time(),
                        puppet
                            .params_path
                            .as_deref()
                            .map(|s| s.rsplit('/').next().unwrap_or(s)),
                        puppet.position,
                        puppet.ai.phase,
                        puppet.health,
                        puppet.ground.last_refusal()
                    );
                }
            }
        }
        // `SS2_AUTO_DEATHS` (T09-694): where the player stood, and every killer in reach of him
        // and the player's place in its own box, when a frame killed him.
        if std::env::var_os("SS2_AUTO_DEATHS").is_some()
            && let (Some((deaths, feet)), Some(p)) = (before, self.playing())
            && p.session.deaths() > deaths
        {
            eprintln!(
                "DEATH t={:.2} from {feet:?}, respawned at {:?}",
                self.time(),
                p.session.feet()
            );
            let g = p.session.gameplay();
            for (id, killer, placement) in g.killers() {
                let local = placement.inverse().transform_point3(feet);
                if local.abs().max_element() < 60.0 {
                    eprintln!(
                        "  killer {} #{} sizes {:?} instant {} abyss {} player in its box at {local:?}",
                        g.entity_name(id).unwrap_or("?"),
                        id.to_u64(),
                        killer.sizes,
                        killer.instant,
                        killer.abyss
                    );
                }
            }
        }
        // `SS2_AUTO_HURT`: what stood near the player when a frame cost him this much health
        // (T09-694: what kills the bot on `5_6`'s second island).
        if let Some(limit) = std::env::var("SS2_AUTO_HURT")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            && let Some(p) = self.playing()
            && p.session.health() < limit
        {
            let feet = p.session.feet();
            eprintln!(
                "HURT t={:.2} health {} at {feet:?}",
                self.time(),
                p.session.health()
            );
            for e in p.session.gameplay().alive_puppets() {
                if e.position.distance(feet) < 20.0 {
                    eprintln!(
                        "  near {:?} at {:?} ai {:?} health {}",
                        e.params_path
                            .as_deref()
                            .map(|s| s.rsplit('/').next().unwrap_or(s)),
                        e.position,
                        e.ai.phase,
                        e.health
                    );
                }
            }
        }
        // A hit can be bigger than the refill (a boss's rock: [`Self::refill_to_the_most`]): the
        // lives it costs are given back through the game-over screen's "Continue". Since T09-209
        // a death also puts the level back to the start of its chapter.
        if self.playing().is_some_and(|p| p.session.game_over()) {
            let _ = self.a.state.apply(ss2_ui::MenuCommand::ContinuePlaying);
            self.a.continue_after_game_over();
            self.continues += 1;
        }
        let time = self.time();
        let Some(Phase::Playing(playing)) = &mut self.a.phase else {
            return false;
        };
        let gameplay = playing.session.gameplay_mut();
        if let Some(log) = &mut self.door_log {
            for (id, door) in gameplay.doors() {
                let seen = log.entry(id).or_insert_with(|| {
                    (
                        None,
                        None,
                        format!(
                            "{} #{} at {:?}",
                            gameplay.entity_name(id).unwrap_or("?"),
                            id.index(),
                            gameplay.door_placement(id).map(|p| p.position)
                        ),
                    )
                });
                if !door.locked && seen.0.is_none() {
                    seen.0 = Some(time);
                }
                if door.state != DoorState::Closed && seen.1.is_none() {
                    seen.1 = Some(time);
                }
            }
        }
        for (name, object) in gameplay.take_event_log() {
            self.objects.push(object);
            let object = object.and_then(|o| gameplay.entity_name(o)).unwrap_or("?");
            self.events.push((time, format!("{name}@{object}")));
        }
        true
    }

    /// With `SS2_FRAMES_OUT` set, save what the player sees looking at `towards` as
    /// `<name>.png` there; nothing otherwise (the drive itself draws nothing).
    fn picture(&mut self, name: &str, towards: Vec3) {
        if self.pictures.is_none() || self.playing().is_none() {
            return;
        }
        let (folder, mut renderer) = self.pictures.take().expect("checked");
        let _guard = crate::test_frames::gpu_guard();
        if renderer.is_none() {
            renderer = Renderer::new_offscreen((960, 540)).ok();
        }
        self.a.renderer = renderer;
        self.playing_mut().session.look_at(towards);
        // Two frames: the first uploads what is new, the second draws it posed.
        self.frame();
        self.frame();
        if let (Some(renderer), Some(Phase::Playing(playing))) =
            (self.a.renderer.as_mut(), self.a.phase.as_ref())
        {
            let camera = playing.session.rendered_camera(16.0 / 9.0);
            let image = renderer
                .render_world_to_image(&camera, None, crate::level_session::SKY)
                .expect("a frame");
            crate::screenshot::save_png(&folder.join(format!("{name}.png")), &image)
                .expect("saved");
        }
        let renderer = self.a.renderer.take();
        self.pictures = Some((folder, renderer));
    }

    fn wait(&mut self, seconds: f32) {
        let end = self.time() + seconds;
        while self.time() < end && self.frame() {}
    }

    /// Play until `done` or for `seconds`; whether `done` came true.
    fn run_until(&mut self, seconds: f32, done: impl Fn(&Self) -> bool) -> bool {
        let end = self.time() + seconds;
        while !done(self) {
            if self.time() >= end || !self.frame() {
                return done(self);
            }
        }
        true
    }

    fn seen(&self, event: &str) -> bool {
        self.events.iter().any(|(_, e)| e == event)
    }

    /// Wait for `event`, failing with the last events if it does not come.
    #[track_caller]
    fn expect(&mut self, event: &str, seconds: f32) {
        if !self.run_until(seconds, |d| d.seen(event)) {
            let chapters: Vec<_> = self
                .events
                .iter()
                .filter(|(_, e)| {
                    e.starts_with("Started@")
                        || e.starts_with("Finished@")
                        || e.starts_with("PlayerBorn")
                })
                .map(|(t, e)| format!("{t:.0} {e}"))
                .collect();
            panic!(
                "{event} did not happen within {seconds} s (t = {:.1} s); chapters so far: {chapters:?}; last events: {:#?}",
                self.time(),
                self.recent(30)
            );
        }
    }

    fn recent(&self, n: usize) -> &[(f32, String)] {
        &self.events[self.events.len().saturating_sub(n)..]
    }

    fn teleport(&mut self, feet: Vec3) {
        self.playing_mut().session.teleport(feet);
    }

    /// The key that is bound to "use": the install's own profile is imported into the controls
    /// (`E` is not the use key of every profile), so the drive asks the bindings.
    fn use_key(&self) -> KeyCode {
        self.key_for(crate::controls::USE)
    }

    /// The key that is bound to `action`.
    fn key_for(&self, action: &str) -> KeyCode {
        self.a
            .controls
            .keys()
            .bindings(action)
            .iter()
            .find_map(|b| match b {
                ss2_platform_api::Binding::Key(key) => Some(*key),
                _ => None,
            })
            .expect("the action has a key")
    }

    fn key(&mut self, key: KeyCode, pressed: bool) {
        run_script(
            &mut self.a,
            [InputEvent::Key {
                key,
                pressed,
                repeat: false,
            }
            .into()],
        );
    }

    fn set_walking(&mut self, on: bool) {
        if self.walking != on {
            self.walking = on;
            self.key(KeyCode::W, on);
        }
    }

    fn set_firing(&mut self, on: bool) {
        if self.firing != on && self.playing().is_some() {
            self.firing = on;
            run_script(
                &mut self.a,
                [InputEvent::MouseButton {
                    button: MouseButton::Left,
                    pressed: on,
                }
                .into()],
            );
        }
    }

    /// Walk in a straight line to `to` (the keys, through the walk controller): `false` if the
    /// player is not within `reach` of it in the level plane after `seconds`.
    fn walk_to(&mut self, to: Vec3, reach: f32, seconds: f32) -> bool {
        let end = self.time() + seconds;
        let arrived = loop {
            // Gone, or the level's exit was taken on the way: nowhere is left to walk to.
            if !self.on_level() {
                break true;
            }
            let feet = self.session().feet();
            let flat = Vec3::new(to.x - feet.x, 0.0, to.z - feet.z);
            if flat.length() <= reach {
                break true;
            }
            if self.time() >= end {
                break false;
            }
            let eye = self.session().camera().position;
            self.playing_mut()
                .session
                .look_at(Vec3::new(to.x, eye.y, to.z));
            self.set_walking(true);
            self.frame();
        };
        if self.playing().is_some() {
            self.set_walking(false);
        }
        arrived
    }

    /// Give the minigun and fill its ammunition, and hold it.
    fn arm(&mut self) {
        let playing = self.playing_mut();
        let weapons = playing.weapons.as_mut().expect("game data: an inventory");
        weapons.receive_weapon(MINIGUN);
        let cap = weapon_data::ammo_cap(AmmoKind::Bullets);
        weapons.ammo_mut().set_cap(AmmoKind::Bullets, cap);
        weapons.ammo_mut().add(AmmoKind::Bullets, cap);
        if self.playing_mut().weapons.as_ref().unwrap().current() != Some(MINIGUN) {
            self.a.request_weapon_switch(SwitchRequest::Index(MINIGUN));
            let held = self.run_until(5.0, |d| {
                d.playing()
                    .and_then(|p| p.weapons.as_ref())
                    .and_then(PlayerWeapons::current)
                    == Some(MINIGUN)
            });
            assert!(held, "the minigun never came up");
        }
    }

    /// Shoot the puppet `id` to death, standing near it: `false` if no place tried let the shots
    /// kill it within `seconds`.
    fn kill(&mut self, id: EntityId, seconds: f32) -> bool {
        let end = self.time() + seconds;
        let mut attempt = 0u32;
        let mut place_until = 0.0;
        let mut health = f32::MAX;
        while self.playing().is_some() {
            let Some((at, now)) = self
                .session()
                .gameplay()
                .puppet(id)
                .filter(|p| p.alive)
                .map(|p| (p.position, p.health))
            else {
                break;
            };
            if self.time() >= end {
                self.set_firing(false);
                return false;
            }
            if self.time() >= place_until {
                // Another side (and a nearer or higher place) when the shots are not landing.
                if now >= health || place_until == 0.0 {
                    let spot = |attempt: u32| {
                        let angle = attempt as f32 * 2.4;
                        let distance = [8.0, 4.0, 14.0, 2.5][(attempt / 3 % 4) as usize];
                        let up = [0.2, 2.0, 0.2, 5.0][(attempt / 5 % 4) as usize];
                        at + Vec3::new(angle.cos() * distance, up, angle.sin() * distance)
                    };
                    let next = (attempt..attempt + 20)
                        .find(|&n| self.can_shoot_from(spot(n), at))
                        .unwrap_or(attempt);
                    self.teleport(spot(next));
                    attempt = next + 1;
                }
                health = now;
                place_until = self.time() + 1.5;
                self.arm();
            }
            self.playing_mut().session.look_at(at + Vec3::Y * 1.0);
            self.set_firing(true);
            self.frame();
        }
        self.set_firing(false);
        true
    }

    /// Whether a player put at `spot` to shoot at a puppet at `at` is in the open, with ground
    /// somewhere under him (from inside a hill, or over nothing, he drops out of the world, which
    /// puts the level back to its chapter's start), and outside [`Self::keep_out`].
    fn can_shoot_from(&self, spot: Vec3, at: Vec3) -> bool {
        let gameplay = self.session().gameplay();
        // The player's box there, and what he drops through on the way to the ground.
        let (low, high) = (
            spot - Vec3::new(0.5, 6.0, 0.5),
            spot + Vec3::new(0.5, 2.0, 0.5),
        );
        if gameplay.trigger_areas().any(|(id, area)| {
            gameplay
                .entity_name(id)
                .is_some_and(|name| self.keep_out.contains(&name))
                && area.touches_box(low, high)
        }) {
            return false;
        }
        let world = self.session().collision_world();
        // The level itself, as the walker collides with it: not the puppet's own body.
        let level = QueryFilter {
            mask: Layers::PLATFORM,
            ..QueryFilter::default()
        };
        let met = |from: Vec3, to: Vec3| {
            Ray::new(from, to - from).and_then(|ray| world.raycast(&ray, from.distance(to), &level))
        };
        let chest = Vec3::Y;
        met(at + chest, spot + chest).is_none()
            && met(spot + chest, spot - Vec3::Y * 200.0).is_some()
    }

    /// Shoot the puppet `id` to death **without teleporting**: from where the player stands, and
    /// while the shots do not land, from one place of `stands` after another (nearest to the
    /// puppet first), walking there. `false` after `seconds`.
    fn kill_on_foot(&mut self, id: EntityId, stands: &[Vec3], seconds: f32) -> bool {
        let end = self.time() + seconds;
        let mut next = 0;
        self.arm();
        loop {
            // Shoot from here for as long as it hurts.
            let mut health = f32::MAX;
            let mut check = self.time() + 1.5;
            let at = loop {
                let Some((at, now)) = self
                    .session()
                    .gameplay()
                    .puppet(id)
                    .filter(|p| p.alive)
                    .map(|p| (p.position, p.health))
                else {
                    self.set_firing(false);
                    return true;
                };
                if self.time() >= check {
                    if now >= health {
                        break at;
                    }
                    health = now;
                    check = self.time() + 1.5;
                }
                if health == f32::MAX {
                    health = now;
                }
                self.playing_mut().session.look_at(at + Vec3::Y * 1.0);
                self.set_firing(true);
                if !self.frame() {
                    return true;
                }
            };
            self.set_firing(false);
            if self.time() >= end {
                return false;
            }
            let mut order = stands.to_vec();
            order.sort_by(|a, b| a.distance(at).total_cmp(&b.distance(at)));
            if !self.walk_to(order[next % order.len()], 1.0, 8.0) {
                // Caught on a hut: back off it, to one side and then the other.
                let side = if next % 2 == 0 {
                    KeyCode::A
                } else {
                    KeyCode::D
                };
                for key in [KeyCode::S, side, KeyCode::Space] {
                    self.key(key, true);
                }
                self.wait(1.5);
                if self.playing().is_none() {
                    return true;
                }
                for key in [KeyCode::S, side, KeyCode::Space] {
                    self.key(key, false);
                }
            }
            next += 1;
        }
    }

    /// The living puppets that fight against the player.
    fn enemies(&self) -> Vec<(EntityId, Vec3)> {
        self.session()
            .gameplay()
            .alive_puppets()
            .filter(|p| p.alignment == ss2_game::entities::Alignment::Evil && p.present())
            // Nobody can shoot those a script has made invulnerable for now.
            .filter(|p| !p.invulnerable)
            .map(|p| (p.entity, p.position))
            .collect()
    }

    /// What the interpreter, the triggers and the actions did not understand so far.
    fn unsupported(&self) -> String {
        let g = self.session().gameplay();
        format!(
            "macros {:?}\nactions {:?}\ntargets {:?}",
            g.macros().unsupported(),
            g.unsupported_actions_by_class(),
            g.trigger_unsupported_targets()
        )
    }

    /// The centre of the first trigger area (or else entity) called `name`.
    fn place(&self, name: &str) -> Vec3 {
        let g = self.session().gameplay();
        g.trigger_areas()
            .find(|(id, _)| g.entity_name(*id) == Some(name))
            .map(|(_, area)| area.position)
            .or_else(|| {
                g.named_entities()
                    .find(|(_, n)| *n == name)
                    .and_then(|(id, _)| g.entity_position(id))
            })
            .unwrap_or_else(|| panic!("no entity is called {name}"))
    }
}

/// Kill every enemy there is, one after another, until `done`; fails with the ones the shots
/// could not kill.
#[track_caller]
fn fight(d: &mut Driver, seconds: f32, done: impl Fn(&Driver) -> bool) {
    let end = d.time() + seconds;
    while !done(d) {
        assert!(
            d.time() < end,
            "the fight did not end in {seconds} s; alive: {:?}; last events: {:#?}",
            d.enemies(),
            d.recent(30)
        );
        match d.enemies().first() {
            Some(&(id, at)) => assert!(d.kill(id, 25.0), "enemy {id:?} at {at} cannot be killed"),
            None => d.wait(0.5),
        }
    }
}

/// The first door of `1_1_jungle` as a person opens it (T09-158): the player's own weight on the
/// plate, then stones carried onto it with the use key.
fn jungle_plate(d: &mut Driver, plate: Vec3) {
    let door = d
        .session()
        .gameplay()
        .named_entities()
        .find(|(_, n)| *n == "Door001")
        .expect("the door")
        .0;
    let is = |d: &Driver, state: DoorState| {
        d.session()
            .gameplay()
            .door(door)
            .is_some_and(|x| x.state == state)
    };
    assert!(
        d.run_until(5.0, |d| is(d, DoorState::Open)),
        "the player's weight did not open the door, at {}",
        d.session().feet()
    );
    // Off the plate: it comes up and the door shuts.
    let off = Vec3::new(plate.x - 0.6, plate.y, plate.z - 4.0);
    assert!(d.walk_to(off, 0.4, 4.0), "at {}", d.session().feet());
    assert!(
        d.run_until(5.0, |d| is(d, DoorState::Closed)),
        "the door stayed open"
    );
    let mut stones: Vec<(EntityId, Vec3)> = d
        .session()
        .gameplay()
        .alive_props()
        .filter(|p| {
            p.model_path
                .as_deref()
                .is_some_and(|m| m.contains("Stone_07"))
        })
        .map(|p| (p.entity, p.position))
        .filter(|(_, at)| at.distance(plate) < 12.0)
        .collect();
    stones.sort_by(|a, b| a.1.distance(plate).total_cmp(&b.1.distance(plate)));
    assert!(stones.len() >= 3, "{stones:?}");
    // Where the stones are put down from, beside the plate.
    let beside = Vec3::new(plate.x - 0.6, plate.y, plate.z - 2.9);
    for (i, &(stone, at)) in stones.iter().take(3).enumerate() {
        // In front of the stone, on the plate's side of it.
        let from = at + (plate - at).with_y(0.0).normalize() * 1.6;
        d.walk_to(from, 0.3, 6.0);
        d.playing_mut().session.look_at(at);
        d.key(d.use_key(), true);
        d.frame();
        d.key(d.use_key(), false);
        assert_eq!(
            d.session().gameplay().carried_prop(),
            Some(stone),
            "stone {i} at {at} not taken from {}",
            d.session().feet()
        );
        assert!(d.walk_to(beside, 0.3, 8.0), "at {}", d.session().feet());
        // Held over the near half of the plate, a little to one side of the others.
        d.playing_mut()
            .session
            .look_at(plate + Vec3::new(i as f32 * 0.5 - 0.5, 1.0, -0.6));
        d.wait(0.6);
        if i == 0 {
            d.picture("1_1_b_stone_in_hand", plate);
        }
        d.key(d.use_key(), true);
        d.frame();
        d.key(d.use_key(), false);
        assert_eq!(d.session().gameplay().carried_prop(), None);
        d.wait(1.0);
        assert_eq!(
            is(d, DoorState::Closed),
            i < 2,
            "after {} stones: {:?}",
            i + 1,
            d.session().gameplay().prop(stone).map(|p| p.position)
        );
    }
    assert!(
        d.run_until(5.0, |d| is(d, DoorState::Open)),
        "the stones did not open the door"
    );
    d.picture("1_1_b_stones_on_plate", plate);
    d.wait(3.0);
    assert!(is(d, DoorState::Open), "the door did not stay open");
    assert!(
        !d.seen("ForceOpen@Chapter002"),
        "only the script's safety opened the door"
    );
}

/// `1_1_jungle` from its start into `1_2`: about a minute and a half of play, 40 s of wall time in
/// a debug build on top of mounting the install.
#[test]
fn the_jungle_is_played_from_its_start_into_the_village_approach() {
    let _ = ss2_testkit::require_game_data!();
    let mut d = Driver::start("1_1_jungle").expect("game data");
    d.wait(3.0);
    assert!(d.seen("Started@Chapter001"));
    let start = d.session().feet();
    d.picture("1_1_a_start", start + Vec3::new(-20.0, 3.0, 20.0));

    // Chapter 1: along the valley, past the two field detectors that bring in the first enemies,
    // to the shotgun.
    for name in ["DetectorArea_SimbaPanic", "DetectorArea002"] {
        let p = d.place(name);
        d.teleport(Vec3::new(p.x, -1.0, p.z));
        d.expect(&format!("Activated@{name}"), 3.0);
    }
    d.wait(4.0);
    assert!(!d.enemies().is_empty(), "the first enemies came");
    fight(&mut d, 60.0, |d| d.seen("SciFisKilled@Chapter001"));

    let shotgun = d.place("SP_Shotgun");
    d.teleport(shotgun + Vec3::new(2.0, 0.5, 0.0));
    d.wait(0.5);
    d.walk_to(shotgun, 0.3, 3.0);
    d.expect("OnePicked@SP_Shotgun", 2.0);

    // T09-158: the shotgun lies on the weight plate. Standing on it opens the stone door, which
    // shuts again behind whoever steps off; three of the stones beside it hold it down.
    jungle_plate(&mut d, shotgun);

    // Chapter 2: on foot through the door, over the hill.
    let gate = d.place("DetectorArea003");
    d.teleport(Vec3::new(gate.x + 6.0, -0.5, gate.z - 9.0));
    d.wait(0.5);
    d.picture("1_1_b_door", gate + Vec3::Y * 2.0);
    assert!(
        d.walk_to(Vec3::new(gate.x, gate.y, gate.z + 3.0), 1.0, 10.0),
        "the door lets the player through"
    );
    d.expect("Started@Chapter002", 3.0);
    d.wait(2.0);
    let hill = d.place("Chapter002_Trigger_Field");
    d.teleport(Vec3::new(hill.x, 17.5, hill.z));
    d.expect("Started@Chapter003", 5.0);

    // Chapter 3: two dropships come and unload; the monkey's mouth is still shut.
    d.expect("DropshipOnPosition@Chapter003", 30.0);
    d.expect("DropshipOnPosition_02@Chapter003", 30.0);
    d.wait(2.0);
    d.teleport(Vec3::new(-65.6, 3.6, 287.4));
    d.wait(0.5);
    let mouth = d.place("DetectorArea004_End");
    d.picture("1_1_c_mouth_shut", mouth);
    d.walk_to(Vec3::new(-67.0, 0.0, 297.0), 0.5, 4.0);
    assert!(
        d.session().feet().z < 294.0,
        "the door in the mouth holds the player out, at {}",
        d.session().feet()
    );
    d.teleport(Vec3::new(-50.0, -4.0, 255.0));
    d.picture("1_1_d_dropship_fight", Vec3::new(-40.0, 0.0, 263.0));
    fight(&mut d, 120.0, |d| d.seen("Finished@Chapter003"));
    // T09-027a: the chapter waits for all three spawners of the dropships' group, not the first.
    for spawner in [
        "SciFi_Commander",
        "SciFi_Multispawner",
        "SciFi_Multispawner02",
    ] {
        assert!(
            d.seen(&format!("AllKilled@{spawner}")),
            "chapter 3 finished before {spawner}'s soldiers were dead"
        );
    }

    // Chapter 4: the door breaks, the barbarian comes out; up the ramp and into the mouth.
    d.expect("Started@Chapter004", 10.0);
    d.wait(4.0);
    d.teleport(Vec3::new(-65.6, 3.6, 287.4));
    d.wait(0.5);
    d.picture("1_1_e_mouth_open", mouth);
    for (x, z) in [
        (-68.6, 289.1),
        (-66.6, 291.1),
        (-67.0, 294.5),
        (-68.6, 302.0),
    ] {
        // The barbarian may stand in the way: shots are not needed to pass him, a second try is.
        if !d.seen("StartNextLevelLink@ChapterControl") {
            d.walk_to(Vec3::new(x, 0.0, z), 0.6, 6.0);
        }
    }
    d.expect("StartNextLevelLink@ChapterControl", 3.0);
    let unsupported = d.unsupported();
    for action in ["macDestroyOnePhase", "macSetHealth"] {
        assert!(!unsupported.contains(action), "{unsupported}");
    }

    // The next level loads and the player keeps what it carried.
    let health = d.session().health();
    assert!(
        d.run_until(10.0, |d| d.playing().is_none()),
        "the level never changed"
    );
    d.until_loaded();
    let playing = d.playing().expect("playing");
    // The world that loaded is the one whose exit leads on to `1_3` (`RIVERDANCE` by name).
    assert!(
        playing.session.gameplay().player_starts().iter().any(|s| s
            .next_level
            .as_deref()
            .is_some_and(|n| n.contains("1_3_Village"))),
        "not 1_2 but {}",
        playing.name
    );
    let weapons = playing.weapons.as_ref().expect("an inventory");
    assert!(weapons.owned().contains(MINIGUN), "the minigun is carried");
    assert!(
        weapons.owned().contains(2),
        "the shotgun picked up is carried"
    );
    assert!(weapons.ammo().count(AmmoKind::Bullets) > 0);
    assert!(playing.session.health() >= health.min(100.0));
    d.wait(3.0);
    let ahead = d.session().feet() + d.session().camera().forward() * 20.0;
    d.picture("1_2_a_start", ahead);
}

/// `1_2_ApproachingVillage` from its start into `1_3` (T09-027b).
#[test]
fn the_village_approach_is_played_from_its_start_into_the_village() {
    let _ = ss2_testkit::require_game_data!();
    let mut d = Driver::start("1_2_approachingvillage").expect("game data");
    d.wait(3.0);
    assert!(d.seen("Started@ChapterInfo001"));
    let start = d.session().feet();
    let ahead = start + d.session().camera().forward() * 20.0;
    d.picture("1_2_a_start", ahead);

    // Chapter 1: to the detector that opens chapter 2 (several areas share its name).
    d.teleport(Vec3::new(-70.0, 9.0, 252.0));
    d.expect("Started@ChapterInfo002", 5.0);

    // Chapter 2: the fight in front of the river, then the end of the shore before the bridge.
    d.teleport(Vec3::new(-59.0, 5.0, 207.0));
    d.wait(4.0);
    fight(&mut d, 90.0, |d| {
        d.seen("AllKilled@Neaderthal") && d.seen("AllKilled@Barbarian_01")
    });
    // The use key, on the bush that hides a secret (it is not needed to finish the level).
    let bush = Vec3::new(-88.2, 9.6, -39.0); // `Secret_Bush`: others share its name
    d.teleport(bush + Vec3::new(2.5, 0.5, 0.0));
    d.wait(1.0);
    d.playing_mut().session.look_at(bush + Vec3::Y * 0.8);
    d.picture("1_2_f_secret_bush", bush + Vec3::Y * 0.8);
    assert!(!d.seen("Used@Secret_Bush"));
    d.key(d.use_key(), true);
    d.frame();
    d.key(d.use_key(), false);
    d.expect("Used@Secret_Bush", 1.0);

    d.teleport(Vec3::new(-52.0, 5.0, -8.0));
    d.wait(0.5);
    d.picture("1_2_b_bridge", Vec3::new(-8.0, 5.0, -8.0));
    d.walk_to(Vec3::new(-44.0, 0.0, -8.0), 1.0, 10.0);
    d.expect("Started@ChapterInfo003", 3.0);

    // Chapter 3: over the bridge on foot; the four spawners beyond it must all be emptied.
    for x in [-28.0, -8.0, 14.0] {
        assert!(
            d.walk_to(Vec3::new(x, 0.0, -8.0), 1.5, 15.0),
            "stopped on the bridge at {}",
            d.session().feet()
        );
    }
    d.expect("Activated@Bridge_destroy", 3.0);
    d.wait(10.0);
    d.picture("1_2_c_bridge_fight", Vec3::new(80.0, 8.0, -20.0));
    // The detector at the village's end starts chapter 4 by itself, whatever still lives: a
    // shooting place inside it would leave the four spawners half emptied.
    d.keep_out = &["DetectorArea018"];
    fight(&mut d, 400.0, |d| d.seen("Started@ChapterInfo004"));
    d.keep_out = &[];
    for spawner in [
        "SP_Barbarian_04",
        "SP_Lizard_02",
        "SP_Neanderthal_04",
        "SP_Barbarian_03",
    ] {
        assert!(
            d.seen(&format!("AllKilled@{spawner}")),
            "chapter 3 finished before {spawner} was empty"
        );
    }

    // Chapter 4: the village, whose door the barbarians are breaking down.
    d.wait(4.0);
    d.teleport(Vec3::new(180.0, 8.0, -128.0));
    d.wait(1.0);
    let door = Vec3::new(208.0, 8.0, -152.0);
    d.picture("1_2_d_village_gate", door);
    assert!(
        !d.seen("StartNextLevelLink@ChapterControl"),
        "left with the village still attacked"
    );
    fight(&mut d, 240.0, |d| {
        ["SP_Neanderthal_05", "SP_Neanderthal_06", "Barbarian_04"]
            .iter()
            .all(|s| d.seen(&format!("AllKilled@{s}")))
    });
    d.wait(1.0);
    d.teleport(Vec3::new(208.0, 8.0, -138.0));
    d.wait(0.5);
    d.picture("1_2_e_gate_cleared", door);
    d.walk_to(Vec3::new(208.0, 0.0, -150.0), 0.8, 10.0);
    d.expect("StartNextLevelLink@ChapterControl", 3.0);

    assert!(
        d.run_until(10.0, |d| d.playing().is_none()),
        "the level never changed"
    );
    d.until_loaded();
    let playing = d.playing().expect("playing");
    assert!(
        playing.session.gameplay().player_starts().iter().any(|s| s
            .next_level
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().contains("1_4_"))),
        "not 1_3 but {}",
        playing.name
    );
    let weapons = playing.weapons.as_ref().expect("an inventory");
    assert!(weapons.owned().contains(MINIGUN), "the minigun is carried");
    d.wait(3.0);
    let ahead = d.session().feet() + d.session().camera().forward() * 20.0;
    d.picture("1_3_a_start", ahead);
}

/// The big banana of `1_2` (T09-216): the use key takes it although it is heavier than the
/// carry limit, it follows the view, and carried into `Secret_Detector` it starts the secret.
#[test]
fn the_big_banana_is_taken_and_carried_into_its_secret_detector() {
    let _ = ss2_testkit::require_game_data!();
    let mut d = Driver::start("1_2_approachingvillage").expect("game data");
    d.wait(1.0);
    let banana = d
        .session()
        .gameplay()
        .alive_props()
        .find(|p| {
            p.model_path
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().contains("banana_big"))
        })
        .map(|p| (p.entity, p.position))
        .expect("the level has its banana");
    let (id, at) = banana;
    // The use ray must reach the banana: from the east the ground lies in between, so the player
    // tries each side in turn.
    for side in [
        Vec3::new(3.0, 0.5, 0.0),
        Vec3::new(-3.0, 0.5, 0.0),
        Vec3::new(0.0, 0.5, 3.0),
        Vec3::new(0.0, 0.5, -3.0),
        Vec3::new(2.0, 1.5, 0.0),
        Vec3::new(-2.0, 1.5, 0.0),
    ] {
        d.teleport(at + side);
        d.wait(1.0);
        d.playing_mut().session.look_at(at + Vec3::Y * 0.3);
        d.wait(0.1);
        d.key(d.use_key(), true);
        d.frame();
        d.key(d.use_key(), false);
        if d.session().gameplay().carried_prop().is_some() {
            break;
        }
    }
    assert_eq!(d.session().gameplay().carried_prop(), Some(id), "taken");
    // Carried to the detector: the player stands there, the banana follows the view.
    let detector = Vec3::new(88.57, 15.29, -33.56);
    d.teleport(detector + Vec3::new(0.0, -6.0, 0.0));
    d.wait(1.0);
    d.playing_mut().session.look_at(detector);
    d.expect("CustomDetection@Secret_Detector", 40.0);
}

/// `1_3_village` from its start into `1_4` (T09-027c), **without a single teleport**: the whole
/// level is one walled village that the player defends on foot.
#[test]
fn the_village_is_defended_on_foot_into_the_city_approach() {
    let _ = ss2_testkit::require_game_data!();
    let mut d = Driver::start("1_3_village").expect("game data");
    d.wait(3.0);
    assert!(d.seen("Started@Chapter001"));
    let gate = Vec3::new(209.0, 9.0, -148.0);
    d.picture("1_3_b_gate_shut", gate);

    // The first enemy is made outside the fence and jumps over it (up the barrier field that
    // keeps the player in).
    let square = Vec3::new(210.0, 7.0, -186.0);
    let inside = |d: &Driver| d.enemies().iter().any(|(_, at)| at.distance(square) < 50.0);
    assert!(
        d.run_until(25.0, inside),
        "no enemy came over the fence; enemies: {:?}",
        d.enemies()
    );

    // Places in the open to shoot from.
    let stands = [
        (209.0, -170.0),
        (209.0, -200.0),
        (193.0, -207.0),
        (227.0, -207.0),
        (227.0, -170.0),
        (193.0, -170.0),
        (209.0, -225.0),
        (209.0, -156.0),
        (180.0, -190.0),
        (240.0, -190.0),
    ]
    .map(|(x, z)| Vec3::new(x, 7.0, z));
    let mut missed = 0;
    let mut broken_seen = false;
    while d.playing().is_some() {
        assert!(
            d.time() < 600.0,
            "the village is not defended; enemies: {:?}; last events: {:#?}",
            d.enemies(),
            d.recent(30)
        );
        if !broken_seen && d.seen("Doors_destroyed@Chapter001") {
            broken_seen = true;
            d.wait(3.0);
            d.picture("1_3_c_gate_broken", gate);
        }
        let feet = d.session().feet();
        let mut enemies = d.enemies();
        enemies.sort_by(|a, b| a.1.distance(feet).total_cmp(&b.1.distance(feet)));
        match enemies.get(missed % enemies.len().max(1)) {
            Some(&(id, _)) => {
                missed = if d.kill_on_foot(id, &stands, 30.0) {
                    0
                } else {
                    missed + 1
                };
            }
            None => d.wait(0.5),
        }
    }
    assert!(broken_seen, "the albino never broke the gate");
    assert!(d.seen("Finished@Chapter001"));
    // T09-027c: a smasher's script swings once and waits for the swing: it used to go round as
    // often as the interpreter let it, for want of `AttackMelee`.
    let at = |event: &str| {
        d.events
            .iter()
            .find(|(_, e)| e == event)
            .map_or_else(|| panic!("no {event}"), |(t, _)| *t)
    };
    let smashing = at("Camera_02_Start@Chapter001") - at("Camera_01_Start@First_Fight");
    let swings = d
        .events
        .iter()
        .filter(|(_, e)| e == "First_Primitive_Start_Smash@Chapter001")
        .count();
    assert!(
        swings > 1 && (swings as f32) < 2.0 * smashing,
        "{swings} swings in {smashing} s"
    );

    d.until_loaded();
    let playing = d.playing().expect("playing");
    assert!(
        playing.session.gameplay().player_starts().iter().any(|s| s
            .next_level
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().contains("1_5_"))),
        "not 1_4 but {}",
        playing.name
    );
    let weapons = playing.weapons.as_ref().expect("an inventory");
    assert!(weapons.owned().contains(MINIGUN), "the minigun is carried");
}
