//! What play makes or reads the first time it needs it (roadmap T03-109): a file from the archives, a texture, a mesh, a
//! large buffer, a pipeline. Each of them holds the frame it falls in, and all of them belong behind the loading screen.
//! `docs/PROFILING.md` says how to start it.
//!
//! The level is entered as the app enters it, and then everything in it happens once: each weapon is taken out and
//! fired, each kind of enemy comes, acts, dies and bursts, each kind of thing that lies about is taken, each ride is
//! ridden and fired from, each kind of prop and scenery is broken, each camera plays, each chapter begins and saves, the
//! player dies and starts again. Every step has a name, and what a frame read or made is told under it. Counts do not
//! depend on how fast the machine is; the times are of one run.

use std::collections::BTreeSet;

use ss2_game::play::PLAYER_TARGET;
use ss2_game::projectile::{DamageHit, DamageType};
use ss2_game::triggers::GameEvent;
use ss2_game::weapon_data::{WEAPON_STEMS, player_weapon_indices};
use ss2_platform_api::Binding;

use super::*;

const BOMB: u16 = 11;
const SNIPER: u16 = 13;
/// The most kinds of scenery broken in one level.
const BROKEN: usize = 60;

/// Some of what is done in a level.
type Part = fn(&mut Uses);

/// One frame, or one press of a key between two of them.
struct Row {
    what: String,
    frame: Frame,
}

struct Uses {
    bench: Bench,
    rows: Vec<Row>,
    /// The level was left: nothing more can happen.
    over: bool,
    /// Everything is given this many times less time: the guard's minute.
    brisk: usize,
}

impl Uses {
    fn new(bench: Bench, brisk: usize) -> Self {
        Self {
            bench,
            rows: Vec::new(),
            over: false,
            brisk,
        }
    }

    /// `frames` frames under the name `what`.
    fn run(&mut self, what: &str, frames: usize) {
        for _ in 0..frames.div_ceil(self.brisk) {
            if self.over {
                return;
            }
            match self.bench.frame() {
                Some(frame) => self.rows.push(Row {
                    what: what.to_owned(),
                    frame,
                }),
                None => {
                    println!("FIRST the level was left: {what}");
                    self.over = true;
                }
            }
        }
    }

    /// What a press does before the next frame, timed and counted like one.
    fn act(&mut self, what: &str, act: impl FnOnce(&mut App)) {
        if self.over {
            return;
        }
        crate::frame_reads::arm(true);
        ss2_render::made::take();
        let at = Instant::now();
        act(&mut self.bench.app);
        let whole = at.elapsed();
        self.rows.push(Row {
            what: format!("{what} (pressed)"),
            frame: Frame {
                whole,
                laps: Vec::new(),
                work: Work::default(),
                reads: crate::frame_reads::take(),
                made: ss2_render::made::take(),
            },
        });
    }

    fn console(&mut self, what: &str, line: &str) {
        let line = line.to_owned();
        self.act(what, |app| {
            app.dev.run(&line);
        });
    }

    /// Press or let go of what `action` is bound to.
    fn key(&mut self, what: &str, action: &str, pressed: bool) {
        let bound = self.bench.app.controls.keys().bindings(action).first();
        let input = match bound {
            Some(&Binding::Key(key)) => InputEvent::Key {
                key,
                pressed,
                repeat: false,
            },
            Some(&Binding::Mouse(button)) => InputEvent::MouseButton { button, pressed },
            _ => return,
        };
        self.act(what, |app| {
            run_script(app, [ScriptStep::from(input)]);
        });
    }

    fn fire(&mut self, what: &str, frames: usize) {
        self.bench.trigger(true);
        self.run(what, frames);
        self.bench.trigger(false);
    }

    fn world(&mut self) -> Option<&mut ss2_game::entities::GameplayWorld> {
        Some(self.bench.playing()?.session.gameplay_mut())
    }

    /// Look at the ground a few metres ahead, so that what is fired hits something.
    fn look_down(&mut self) {
        if let Some(playing) = self.bench.playing() {
            let session = &mut playing.session;
            let ahead = session.camera().forward().with_y(0.0).normalize_or(Vec3::X);
            session.look_at(session.feet() + ahead * 7.0);
        }
    }

    /// Hit what `chosen` picks with `amount` of `kind`: what it is given is the entity.
    fn hit(&mut self, amount: f32, kind: DamageType, chosen: impl Fn(EntityId) -> bool) {
        let Some(playing) = self.bench.playing() else {
            return;
        };
        let world = playing.session.gameplay_mut();
        for target in world.damage_targets_mut() {
            if chosen(EntityId::from_u64(target.collider_id().0)) {
                let point = target.position();
                target.receive_damage(DamageHit {
                    amount,
                    damage_type: kind,
                    dealer: PLAYER_TARGET,
                    direction: Vec3::X,
                    impulse: None,
                    point,
                });
            }
        }
        world.sync_deaths();
    }

    fn weapons(&mut self) {
        let named = |index: u16| {
            let stem = WEAPON_STEMS.iter().find(|(i, _)| *i == index);
            stem.map_or("?", |(_, stem)| *stem)
        };
        let owned: Vec<u16> = self.bench.playing().map_or(Vec::new(), |p| {
            let owned = p.weapons.as_ref().map(PlayerWeapons::owned);
            let has = |i: &u16| owned.is_some_and(|o| o.contains(*i));
            player_weapon_indices().filter(has).collect()
        });
        self.look_down();
        let of = |uses: &mut Self, index: u16, whose: &str| {
            let name = format!("{whose} {}", named(index));
            uses.act(&name, |app| {
                app.request_weapon_switch(SwitchRequest::Index(index));
            });
            uses.run(&format!("{name} comes out"), 70);
            uses.fire(&format!("{name} fires"), 40);
            uses.run(&format!("{name} has fired"), 45);
        };
        for &index in owned.iter().filter(|i| **i != BOMB) {
            of(self, index, "own");
        }
        self.console("give all", "give all");
        self.run("give all", 5);
        for index in player_weapon_indices().filter(|i| *i != BOMB && !owned.contains(i)) {
            of(self, index, "given");
        }
        self.act("sniper again", |app| {
            app.request_weapon_switch(SwitchRequest::Index(SNIPER));
        });
        self.run("sniper again", 70);
        self.key("zoom", crate::controls::ALT_FIRE, true);
        self.key("zoom", crate::controls::ALT_FIRE, false);
        self.run("zoom", 30);
        self.fire("zoomed shot", 30);
        self.key("grenade", crate::controls::GRENADE, true);
        self.run("grenade", 40);
        self.key("grenade", crate::controls::GRENADE, false);
        self.run("grenade", 150);
        self.key("third person", crate::controls::THIRD_PERSON, true);
        self.key("third person", crate::controls::THIRD_PERSON, false);
        self.run("third person", 20);
        self.fire("third person shot", 20);
        self.key("first person", crate::controls::THIRD_PERSON, true);
        self.key("first person", crate::controls::THIRD_PERSON, false);
        self.run("first person", 20);
    }

    fn enemies(&mut self) {
        let Some(world) = self.world() else { return };
        for name in world.cheat_spawn_names() {
            let before: BTreeSet<EntityId> = self.puppets();
            let health = |uses: &mut Self, id: &EntityId| {
                let puppet = uses.world()?.puppet(*id)?;
                Some(puppet.health)
            };
            let comes = format!("{name} comes");
            self.console(&comes, &format!("spawn {name} 1"));
            self.run(&comes, 1);
            let first = self.puppets().difference(&before).next().copied();
            // A boss comes alone.
            if first
                .and_then(|id| health(self, &id))
                .is_none_or(|h| h <= 2000.0)
            {
                self.console(&comes, &format!("spawn {name} 2"));
            }
            self.run(&comes, 119);
            let new: Vec<EntityId> = self.puppets().difference(&before).copied().collect();
            // One of many lives goes through its stages.
            if let Some(first) = new.first()
                && let Some(most) = health(self, first)
                && most > 2000.0
            {
                for part in 1..4 {
                    self.hit(most * 0.25, DamageType::Bullet, |id| new.contains(&id));
                    self.run(&format!("{name} is hurt {part}"), 60);
                }
            }
            if let Some((first, rest)) = new.split_first() {
                if let Some(left) = health(self, first) {
                    self.hit(left + 1.0, DamageType::Bullet, |id| id == *first);
                }
                self.run(&format!("{name} dies"), 60);
                self.hit(1e6, DamageType::Explosion, |id| rest.contains(&id));
                self.run(&format!("{name} bursts"), 60);
            }
            self.console("the others die", "killall");
            self.run("the others die", 10);
        }
    }

    fn puppets(&mut self) -> BTreeSet<EntityId> {
        self.world()
            .map(|w| w.alive_puppets().map(|p| p.entity).collect())
            .unwrap_or_default()
    }

    /// Each kind of thing that lies in the level is walked into, and one of each that a spawner makes.
    fn items(&mut self) {
        let Some(world) = self.world() else { return };
        let makers: Vec<EntityId> = world
            .spawner_infos()
            .into_iter()
            .filter(|s| s.limit_type != EVIL && s.template_params.is_none())
            .map(|s| s.entity)
            .collect();
        for id in makers {
            if let Some(world) = self.world() {
                world.trigger_spawner_spawn_one(id);
            }
        }
        self.run("things are made", 20);
        let mut taken = BTreeSet::new();
        for _ in 0..200 {
            let next = self.world().and_then(|w| {
                let fresh = w.alive_items().find(|i| !taken.contains(&i.model_path));
                fresh.map(|i| (i.model_path.clone(), i.position))
            });
            let Some((model, at)) = next else { break };
            let name = model.as_deref().unwrap_or("?").rsplit('/').next();
            let name = format!("takes {}", name.unwrap_or("?"));
            if let Some(playing) = self.bench.playing() {
                playing.session.teleport(at);
            }
            taken.insert(model);
            self.run(&name, 20);
        }
    }

    fn rides(&mut self) {
        let Some(world) = self.world() else { return };
        let mut kinds = BTreeSet::new();
        let rides: Vec<(EntityId, String)> = world
            .rides()
            .filter_map(|id| {
                let params = world.puppet(id)?.params_path.clone()?;
                kinds.insert(params.clone()).then_some((id, params))
            })
            .collect();
        for (id, params) in rides {
            let name = params.rsplit('/').next().unwrap_or("?").to_owned();
            let mut sits = false;
            self.act(&format!("gets into {name}"), |app| {
                if let Some(Phase::Playing(playing)) = &mut app.phase {
                    sits = playing.session.enter_ride(id, 0);
                }
            });
            if !sits {
                println!("FIRST {name} was not entered");
                continue;
            }
            self.run(&format!("sits in {name}"), 30);
            self.fire(&format!("fires from {name}"), 60);
            self.key(&format!("leaves {name}"), crate::controls::USE, true);
            self.key(&format!("leaves {name}"), crate::controls::USE, false);
            self.run(&format!("leaves {name}"), 30);
        }
    }

    /// One of each kind of prop and scenery breaks, phase by phase.
    fn breaking(&mut self) {
        let Some(world) = self.world() else { return };
        let props = world.alive_props().filter_map(|p| {
            let model = p.model_key()?.into_owned();
            Some((model, p.entity))
        });
        let scenery = world.static_breakables().filter(|s| s.damageable());
        let scenery = scenery.filter_map(|s| Some((s.model()?.to_owned(), s.entity)));
        let mut kinds = BTreeSet::new();
        let all: Vec<(String, EntityId)> = props
            .chain(scenery)
            .filter(|(model, _)| kinds.insert(model.to_ascii_lowercase()))
            .take(BROKEN)
            .collect();
        for (model, id) in all {
            let name = model.rsplit('/').next().unwrap_or("?").to_owned();
            let at = self.world().and_then(|w| {
                let targets = w.damage_target_refs();
                let it = targets.iter().find(|t| t.collider_id().0 == id.to_u64());
                it.map(|t| t.position())
            });
            // Some of what breaks is only seen, or lands, near the player.
            if let (Some(at), Some(playing)) = (at, self.bench.playing()) {
                playing.session.teleport(at + Vec3::new(0.0, 0.5, 6.0));
                playing.session.look_at(at);
            }
            for _ in 0..2 {
                self.hit(1e6, DamageType::Explosion, |hit| hit == id);
                self.run(&format!("breaks {name}"), 25);
            }
        }
    }

    fn cameras(&mut self) {
        let Some(world) = self.world() else { return };
        let cameras: Vec<(EntityId, String)> = world
            .cameras()
            .map(|(id, clip)| (id, clip.to_owned()))
            .collect();
        self.bench.scenes = true;
        for (id, clip) in cameras {
            let Some(world) = self.world() else { return };
            let name = world.entity_name(id).unwrap_or("?").to_owned();
            world.play_camera(id, &clip);
            self.run(&format!("camera {name}"), 60);
            if let Some(world) = self.world() {
                world.set_camera_user_break(id, true);
            }
            self.act("a scene is skipped", App::skip_cutscene);
            self.run(&format!("camera {name}"), 15);
        }
        self.bench.scenes = false;
    }

    fn chapters(&mut self) {
        let Some(world) = self.world() else { return };
        let chain = world.chapter_chain();
        for (n, target) in chain.into_iter().enumerate().skip(1) {
            let Some(world) = self.world() else { return };
            let event = GameEvent::Trigger {
                target,
                source: None,
            };
            world.send_event_after(event, 0.0);
            if let Some(at) = world.chapter_position(target)
                && let Some(playing) = self.bench.playing()
            {
                playing.session.teleport(at + Vec3::Y);
            }
            self.run(&format!("chapter {n} begins"), 90);
        }
        self.act("quick save", App::quick_save);
        self.run("quick save", 5);
    }

    fn death(&mut self) {
        self.console("dies", "god");
        self.run("dies", 2);
        if let Some(playing) = self.bench.playing() {
            playing.session.hurt_by_world(1e6);
        }
        self.run("dies", 150);
        self.fire("starts again", 20);
        self.run("starts again", 90);
        let alive = self
            .bench
            .playing()
            .is_some_and(|p| p.session.vitals().is_alive());
        println!("FIRST after a death the player is alive: {alive}");
        self.console("again", "god");
        self.console("again", "give all");
        self.run("again", 5);
        for index in [4, 5, 6] {
            self.act("again a weapon", |app| {
                app.request_weapon_switch(SwitchRequest::Index(index));
            });
            self.run("again a weapon comes out", 70);
            self.look_down();
            self.fire("again a weapon fires", 40);
        }
        let first = self
            .world()
            .and_then(|w| w.cheat_spawn_names().first().cloned());
        if let Some(name) = first {
            self.console("again an enemy", &format!("spawn {name} 3"));
            self.run("again an enemy", 60);
        }
        self.act("the bomb", |app| {
            app.request_weapon_switch(SwitchRequest::Index(BOMB));
        });
        self.run("the bomb comes out", 70);
        self.fire("the bomb", 20);
        self.run("the bomb", 240);
    }

    /// Tell what was read and made, step by step, and write every frame down.
    fn tell(&self, level: &str) {
        let mut steps: Vec<(&str, u32, Made, Duration, Vec<&str>)> = Vec::new();
        for row in &self.rows {
            let (reads, made) = (&row.frame.reads, row.frame.made);
            if reads.count == 0 && made.count() == 0 {
                continue;
            }
            if steps.last().is_none_or(|s| s.0 != row.what) {
                steps.push((&row.what, 0, Made::default(), Duration::ZERO, Vec::new()));
            }
            if let Some(step) = steps.last_mut() {
                step.1 += reads.count;
                step.2 = step.2.and(made);
                step.3 = step.3.max(row.frame.whole);
                step.4.extend(reads.files.iter().map(String::as_str));
            }
        }
        for (what, reads, made, longest, files) in &steps {
            println!(
                "FIRST {level}: {what}: {reads} files, made {made}, the longest frame {:.1} ms: {}",
                longest.as_secs_f64() * 1e3,
                files.join(" ")
            );
        }
        let count = |of: fn(&Frame) -> u32| self.rows.iter().map(|r| of(&r.frame)).sum::<u32>();
        println!(
            "FIRST {level} in all: {} files, {} things made, in {} steps, {} frames",
            count(|f| f.reads.count),
            count(|f| f.made.count()),
            steps.len(),
            self.rows.len()
        );
        let Some(out) = &self.bench.out else { return };
        let mut text = String::from(
            "what;whole;reads;textures;meshes;buffers;pipelines;shaders;bytes;laps;files\n",
        );
        for row in &self.rows {
            let f = &row.frame;
            let mut laps: Vec<(&str, Duration)> = Vec::new();
            for (name, took) in &f.laps {
                match laps.iter_mut().find(|l| l.0 == *name) {
                    Some(lap) => lap.1 += *took,
                    None => laps.push((name, *took)),
                }
            }
            laps.sort_by_key(|l| std::cmp::Reverse(l.1));
            let laps: Vec<String> = laps
                .iter()
                .filter(|l| l.0 != "frame")
                .take(5)
                .map(|(name, took)| format!("{name} {:.2}", took.as_secs_f64() * 1e3))
                .collect();
            let m = f.made;
            let _ = writeln!(
                text,
                "{};{:.1};{};{};{};{};{};{};{};{};{}",
                row.what,
                f.whole.as_secs_f64() * 1e6,
                f.reads.count,
                m.textures,
                m.meshes,
                m.buffers,
                m.pipelines,
                m.shaders,
                m.bytes,
                laps.join(", "),
                f.reads.files.join(" ")
            );
        }
        std::fs::create_dir_all(out).expect("the folder");
        std::fs::write(out.join(format!("first__{level}.csv")), text).expect("written");
    }
}

/// Files that play may read in a frame, by a part of their name, and why.
const MAY_BE_READ: [(&str, &str); 0] = [];

/// The guard of T03-109: once a level is loaded, about a minute in which every weapon is taken out and fired, those too
/// that it does not have, and every kind of its enemies comes, dies and bursts, reads no file in a frame. Of the campaign's
/// first level, or of `SS2_BUSY_LEVEL`. What it finds belongs behind the loading screen (`level_preload.rs`,
/// `app_entry.rs`) or, when no level can foresee it, to the threads of `late_steps.rs`.
#[test]
fn a_minute_with_every_weapon_and_every_enemy_reads_no_file() {
    let dir = ss2_testkit::require_game_data!();
    let _gpu = crate::test_frames::gpu_guard();
    let asked = std::env::var("SS2_BUSY_LEVEL").unwrap_or_else(|_| "1_1_jungle".to_owned());
    for level in campaign_tests::asked_levels(&dir, &asked, "SS2_BUSY_PART") {
        let Some(mut bench) = Bench::new(&dir) else {
            return;
        };
        bench.enter(&level, None);
        let mut uses = Uses::new(bench, 2);
        uses.run("begins", 30);
        uses.weapons();
        uses.enemies();
        let frames = uses.rows.len();
        let kinds: BTreeSet<&str> = uses.rows.iter().map(|r| r.what.as_str()).collect();
        println!(
            "FIRST {level}: {frames} frames, {} things done",
            kinds.len()
        );
        assert!(!uses.over && frames > 1500, "{level}: {frames} frames");
        let read = uses.rows.iter().flat_map(|r| {
            let files = r.frame.reads.files.iter();
            files.map(|file| (r.what.as_str(), file.to_ascii_lowercase()))
        });
        let unforeseen: Vec<_> = read
            .filter(|(_, file)| !MAY_BE_READ.iter().any(|(part, _)| file.contains(part)))
            .collect();
        assert!(
            unforeseen.is_empty(),
            "{level}: read in play: {unforeseen:#?}"
        );
    }
}

/// `SS2_BUSY_LEVEL` names levels (commas) or `all`, `SS2_FIRST_PARTS` some of the parts below (commas).
#[test]
#[ignore = "a measurement, run by name"]
fn what_a_level_does_for_the_first_time() {
    let dir = ss2_testkit::require_game_data!();
    let _gpu = crate::test_frames::gpu_guard();
    let Ok(asked) = std::env::var("SS2_BUSY_LEVEL") else {
        eprintln!("skipped: no level asked for");
        return;
    };
    let saves = std::env::temp_dir().join(format!("ss2-first-use-saves-{}", std::process::id()));
    std::fs::create_dir_all(&saves).expect("a folder for the saves");
    for level in campaign_tests::asked_levels(&dir, &asked, "SS2_BUSY_PART") {
        let Some(mut bench) = Bench::new(&dir) else {
            return;
        };
        bench.app.save_dir = Some(saves.clone());
        bench.enter(&level, None);
        let mut uses = Uses::new(bench, 1);
        uses.run("begins", 90);
        let parts: [(&str, Part); 8] = [
            ("weapons", Uses::weapons),
            ("enemies", Uses::enemies),
            ("items", Uses::items),
            ("rides", Uses::rides),
            ("breaking", Uses::breaking),
            ("cameras", Uses::cameras),
            ("death", Uses::death),
            // Last: the last chapter of most levels leads out of them.
            ("chapters", Uses::chapters),
        ];
        let chosen = std::env::var("SS2_FIRST_PARTS").ok();
        for (name, part) in parts {
            let wanted = |chosen: &String| chosen.split(',').any(|c| c == name);
            if chosen.as_ref().is_none_or(wanted) {
                part(&mut uses);
            }
        }
        uses.tell(&level);
        crate::save_writer::flush();
    }
    let _ = std::fs::remove_dir_all(&saves);
}
