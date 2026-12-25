//! Offscreen frames of the circular saw and the beam gun at work on a real level (T09-015g,
//! T09-015h; data and GPU gated, `SS2_FRAMES_OUT` keeps the PNGs): the play session and the held weapon's own machine stepped
//! as the app steps them, then a picture from the player's rendered camera with the weapon in
//! hand.

use ss2_core::math::Vec3;
use ss2_game::play::{PlayInput, PlaySession};
use ss2_game::weapon_data::WeaponDataCache;
use ss2_game::weapon_state::WeaponEvent;
use ss2_game::weapon_switch::{AutoChangeWeapon, InventoryEvent, PlayerWeapons, starting_weapons};
use ss2_render::{RenderError, Renderer};
use ss2_render_api::Camera;
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::{GameData, SKY, WorldUpload, data_dir, pose_skinned, upload};
use crate::combat_particles::Fight;
use crate::muzzle::{Muzzle, Sight, ViewModelSlots};
use crate::particles_view::LevelParticles;
use crate::puppet_render::{self, PuppetModelCache};
use crate::test_frames::{differing_pixels, gpu_guard, read_png};
use crate::viewmodel::{self, WeaponViewModel};

const DT: f32 = 1.0 / 60.0;
const SIZE: (u32, u32) = (960, 540);
const KLEER: &str = "Content/SeriousSam2/Databases/Puppets/Enemies/Kleer.ep";

struct Stage {
    game: GameData,
    renderer: Renderer,
    uploaded: WorldUpload,
    session: PlaySession,
    cache: PuppetModelCache,
    weapons: PlayerWeapons,
    weapon_cache: WeaponDataCache,
    viewmodel: WeaponViewModel,
    particles: LevelParticles,
    muzzle: Muzzle,
    /// Where the effects are watched from, when not from the player's eye.
    eye: Option<Vec3>,
    time: f32,
}

impl Stage {
    /// `level` as the app plays it with `weapon` in hand; `None` without a GPU adapter.
    fn new(level: &str, weapon: u16) -> Option<Self> {
        match Renderer::new_offscreen((16, 16)) {
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return None;
            }
            Err(e) => panic!("{e}"),
            Ok(_) => {}
        }
        let game = GameData::open(&data_dir(None).unwrap()).unwrap();
        let info = game.find(level).expect("the level").clone();
        let scene = game.load(&info, &mut |_| {}).unwrap();
        let physics = ss2_world::collision::build_static(&scene).unwrap();
        let mut session = PlaySession::new(scene.clone(), physics);
        let wld = game.vfs().read(&info.wld).unwrap();
        session.spawn_gameplay_entities(&wld).unwrap();
        let mut renderer = Renderer::new_offscreen(SIZE).unwrap();
        let uploaded = upload(&mut renderer, &scene).unwrap();
        renderer.set_world(uploaded.static_batches.clone()).unwrap();
        let mut weapon_cache = WeaponDataCache::new(false);
        let weapons = PlayerWeapons::new(
            starting_weapons(false),
            AutoChangeWeapon::Off,
            weapon,
            &mut weapon_cache,
            game.vfs(),
        );
        let viewmodel = viewmodel::load_weapon_viewmodel(&mut renderer, game.vfs(), weapon)
            .expect("the weapon's model");
        let mut particles = LevelParticles::load(session.gameplay(), game.vfs());
        particles.load_fight(&scene, session.gameplay(), game.vfs());
        Some(Self {
            particles,
            muzzle: Muzzle::default(),
            eye: None,
            game,
            renderer,
            uploaded,
            session,
            cache: PuppetModelCache::new(),
            weapons,
            weapon_cache,
            viewmodel,
            time: 0.0,
        })
    }

    /// A Kleer that only stands there, `at`, with `health`.
    fn kleer(&mut self, at: Vec3, health: i64) -> EntityId {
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
        let report = self.session.gameplay_mut().spawn_records(&[record]);
        let entity = report.entities[0].1.expect("the Kleer spawned");
        self.session.resolve_enemy_attacks(self.game.vfs());
        // Resolving gives it the parameter file's health (T09-062); this one has to outlast the test.
        let puppet = self.session.gameplay_mut().puppet_mut(entity).unwrap();
        (puppet.health, puppet.max_health) = (health as f32, health as f32);
        entity
    }

    /// Step the play and the weapon for `seconds` with the trigger `held`; the number of firings.
    fn run(&mut self, seconds: f32, held: bool) -> u32 {
        let mut fired = 0;
        for _ in 0..(seconds / DT).round() as u32 {
            self.session.update(&PlayInput::default(), DT);
            self.time += DT;
            let vfs = self.game.vfs();
            for event in self.weapons.step(DT, held, &mut self.weapon_cache, vfs) {
                match event {
                    InventoryEvent::Weapon {
                        event: WeaponEvent::BeamStarted,
                        ..
                    } => self.muzzle.beam_started(self.time),
                    InventoryEvent::Weapon {
                        event: WeaponEvent::BeamStopped { .. },
                        ..
                    } => self.muzzle.beam_stopped(),
                    _ => {}
                }
                if let InventoryEvent::Weapon {
                    weapon,
                    event: WeaponEvent::Fired { count, fire_power },
                } = event
                {
                    fired += count;
                    self.viewmodel.note_fired(self.time, 0.0);
                    let model = &self.viewmodel;
                    let view = self.session.view();
                    self.muzzle
                        .fired(&viewmodel::Posed { model, view }, self.time);
                    let outcome = self
                        .session
                        .fire_weapon_shot(weapon, fire_power, count, false, vfs, &mut [])
                        .unwrap();
                    if let Some(tick) = outcome.beams.last() {
                        self.muzzle.beam_length(tick.length);
                    }
                }
            }
            self.casings();
            self.effects();
        }
        fired
    }

    /// Step what the weapon's shots show and throw, as the app does.
    fn casings(&mut self) {
        let model = &self.viewmodel;
        let view = self.session.view();
        let aspect = SIZE.0 as f32 / SIZE.1 as f32;
        let sight = Sight {
            camera: self.session.rendered_camera(aspect),
            aspect,
            pass_fov_x: ss2_render::widen_fov_x(self.viewmodel.fov(), aspect).unwrap(),
        };
        self.muzzle
            .update(&viewmodel::Posed { model, view }, self.time, Some(sight));
    }

    /// One frame of the fight's effects, as the app plays them.
    fn effects(&mut self) {
        let fight = Fight {
            events: self.session.take_combat_fx(),
            projectiles: self.session.projectiles().views().collect(),
            burning: Vec::new(),
            bones: &|_| Vec::new(),
        };
        self.particles.fight(fight, self.game.vfs());
        let eye = self.eye.unwrap_or(self.session.camera().position);
        self.particles.update(self.session.gameplay_mut(), DT, eye);
    }

    /// The player's view now, with the weapon in hand.
    fn picture(&mut self, name: &str) -> Vec<u8> {
        let camera = self.session.rendered_camera(SIZE.0 as f32 / SIZE.1 as f32);
        self.picture_from(camera, true, name)
    }

    /// The level from `camera`, with the weapon in hand when `held`.
    fn picture_from(&mut self, camera: Camera, held: bool, name: &str) -> Vec<u8> {
        let (draws, mut puppet_draws, _) = puppet_render::rebuild(
            &mut self.renderer,
            self.game.vfs(),
            self.session.gameplay(),
            &mut self.cache,
            self.uploaded.base_skinned.len(),
            self.time,
        );
        draws.send(&mut self.renderer).unwrap();
        pose_skinned(&mut self.renderer, self.session.scene(), self.time).unwrap();
        let mut anims = crate::script_anim::ScriptDraw::default();
        puppet_render::pose(
            &mut self.renderer,
            &mut puppet_draws,
            &self.cache,
            self.session.gameplay(),
            &mut anims.anims,
            self.time,
        )
        .unwrap();
        let weapon =
            held.then(|| viewmodel::pose(&self.viewmodel, self.time, &self.session.view()));
        self.renderer.set_viewmodel(weapon).unwrap();
        let view = self.session.view();
        let model = &self.viewmodel;
        let posed = viewmodel::Posed { model, view };
        let posed = held.then_some(&posed as &dyn ViewModelSlots);
        let mut shots = Default::default();
        self.muzzle.append(
            &mut self.renderer,
            Some(self.game.vfs()),
            posed,
            self.time,
            &mut shots,
        );
        self.muzzle.send(&mut self.renderer, &shots);
        self.particles.draw(
            &mut self.renderer,
            Some(self.game.vfs()),
            &camera,
            &Default::default(),
        );
        self.renderer
            .set_fog(self.session.scene().fog_at(camera.position))
            .unwrap();
        let image = self
            .renderer
            .render_world_to_image(&camera, None, SKY)
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let dir = std::env::var_os("SS2_FRAMES_OUT")
            .map_or_else(|| temp.path().to_path_buf(), std::path::PathBuf::from);
        let out = dir.join(format!("{name}.png"));
        crate::screenshot::save_png(&out, &image).unwrap();
        read_png(&out)
    }

    /// Where a puppet `ahead` metres in front of the player stands.
    fn ahead(&self, ahead: f32) -> Vec3 {
        let forward = self.session.camera().forward();
        let flat = Vec3::new(forward.x, 0.0, forward.z).normalize();
        self.session.feet() + flat * ahead
    }
}

#[test]
fn the_saw_is_drawn_cutting_a_kleer() {
    let _dir = ss2_testkit::require_game_data!();
    let _gpu = gpu_guard();
    let Some(mut stage) = Stage::new("1_1_jungle", 0) else {
        return;
    };
    stage.run(0.5, false);
    let at = stage.ahead(1.8);
    let kleer = stage.kleer(at, 5000);
    stage.run(0.3, false);
    let health = |s: &Stage| s.session.gameplay().puppet(kleer).map(|p| p.health);
    let before = health(&stage).expect("the Kleer");
    let idle = stage.picture("saw_idle");
    let fired = stage.run(1.6, true);
    let after = health(&stage).expect("still standing");
    let cutting = stage.picture("saw_cutting");
    let contacts = stage.session.take_weapon_contacts();
    eprintln!(
        "saw: {fired} cuts, Kleer health {before} -> {after}, {} contacts of the middle ray,          {} particles alive",
        contacts.len(),
        stage.particles.live_particles()
    );
    assert!(
        stage.particles.live_particles() > 0,
        "the touch throws up an effect"
    );
    assert!(fired >= 12, "{fired}");
    assert!(
        before - after >= 10.0 * (fired as f32 - 1.0),
        "{before} {after}"
    );
    assert!(!contacts.is_empty());
    assert!(differing_pixels(&idle, &cutting) > 100);
}

#[test]
fn the_beam_gun_is_drawn_burning_a_kleer_and_missing() {
    use ss2_game::weapon_data::AmmoKind;
    let _dir = ss2_testkit::require_game_data!();
    let _gpu = gpu_guard();
    let Some(mut stage) = Stage::new("1_1_jungle", 15) else {
        return;
    };
    stage.weapons.ammo_mut().add(AmmoKind::Plasma, 300);
    stage.run(0.5, false);
    let at = stage.ahead(5.0);
    let kleer = stage.kleer(at, 5000);
    stage.run(0.3, false);
    // Aim at the middle of it.
    let middle = stage
        .session
        .gameplay()
        .puppet(kleer)
        .expect("the Kleer")
        .position
        + Vec3::Y;
    stage.session.look_at(middle);
    let health = |s: &Stage| s.session.gameplay().puppet(kleer).map(|p| p.health);
    let before = health(&stage).expect("the Kleer");
    let idle = stage.picture("beam_idle");
    let ticks = stage.run(1.2, true);
    let after = health(&stage).expect("still standing");
    let burning = stage.picture("beam_hit");
    let contacts = stage.session.take_weapon_contacts();
    eprintln!(
        "beam: {ticks} ticks, Kleer health {before} -> {after}, {} contacts, {} particles alive",
        contacts.len(),
        stage.particles.live_particles()
    );
    assert!(ticks >= 12, "{ticks}");
    assert_eq!(before - after, 14.0 * ticks as f32);
    assert!(stage.particles.live_particles() > 0);
    assert!(differing_pixels(&idle, &burning) > 100);
    // T09-156: the beam itself is on the screen while it is on.
    stage.muzzle.beam_stopped();
    let without = stage.picture("beam_off");
    let seen = differing_pixels(&burning, &without);
    eprintln!("beam model: {seen} pixels differ with the beam taken away");
    assert!(seen > 1000, "the beam is drawn: {seen}");

    // Into the open sky: nothing is met and the miss effect plays at the end of the range, seen
    // here from four metres short of it.
    stage.run(0.5, false);
    let eye = stage.session.camera().position;
    let forward = stage.session.camera().forward();
    stage
        .session
        .look_at(eye + Vec3::new(forward.x, 0.8, forward.z));
    stage.run(0.1, false);
    let aim = stage.session.camera();
    let end = aim.position + aim.forward() * 100.0;
    let near = Camera {
        position: end - aim.forward() * 4.0,
        ..aim
    };
    stage.eye = Some(near.position);
    stage.run(3.0, false);
    let clear = stage.picture_from(near, false, "beam_miss_before");
    stage.run(1.0, true);
    let missing = stage.picture_from(near, false, "beam_miss");
    let changed = differing_pixels(&clear, &missing);
    eprintln!("beam into the sky: {changed} pixels changed at the end of the beam");
    assert!(
        stage.session.take_weapon_contacts().is_empty(),
        "nothing met"
    );
    assert!(changed > 100, "the miss effect: {changed}");
}

/// T04-051: the minigun at work throws its casings into the world.
#[test]
fn the_minigun_is_drawn_throwing_casings() {
    use ss2_game::weapon_data::AmmoKind;
    let _dir = ss2_testkit::require_game_data!();
    let _gpu = gpu_guard();
    let Some(mut stage) = Stage::new("1_1_jungle", 5) else {
        return;
    };
    stage.weapons.ammo_mut().add(AmmoKind::Bullets, 300);
    stage.run(0.5, false);
    assert!(
        !stage.viewmodel.shots().events.is_empty(),
        "the minigun's shot events"
    );
    let fired = stage.run(2.0, true);
    assert!(fired > 10, "{fired}");
    let live = stage.muzzle.live_casings();
    stage.picture("minigun_casings");
    stage.run(3.0, false);
    eprintln!("minigun: {fired} shots, {live} casings in the air");
    assert!(live >= 10, "casings in the air: {live}");
    assert_eq!(stage.muzzle.live_casings(), 0, "they expire");
}

/// The three weapons the first level starts with, each drawn at rest, and the saw's blades turning
/// (`SS2_FRAMES_OUT` keeps the pictures).
#[test]
fn the_starting_weapons_are_drawn_in_view() {
    let _dir = ss2_testkit::require_game_data!();
    let _gpu = gpu_guard();
    for (weapon, name) in [(0, "saw"), (1, "zapgun"), (12, "colt")] {
        let Some(mut stage) = Stage::new("1_1_jungle", weapon) else {
            return;
        };
        stage.run(0.5, false);
        let camera = stage.session.rendered_camera(SIZE.0 as f32 / SIZE.1 as f32);
        let empty = stage.picture_from(camera, false, &format!("held_none_{name}"));
        let held = stage.picture(&format!("held_{name}"));
        assert!(differing_pixels(&empty, &held) > 2000, "{name}");
        if weapon != 0 {
            continue;
        }
        let machine = |s: &Stage| s.weapons.machine().unwrap().state();
        for _ in 0..20 {
            stage.run(DT, true);
            let spin = stage
                .weapons
                .spin_ratio(&mut stage.weapon_cache, stage.game.vfs());
            let state = machine(&stage);
            stage.viewmodel.set_state(state, spin, stage.time);
        }
        let turning = stage.picture("held_saw_turning");
        assert!(differing_pixels(&held, &turning) > 200);
    }
}
