use ss2_audio_api::NullAudio;
use ss2_core::math::Mat4;
use ss2_game::combat_fx::{DeathBurst, ProjectileBurst, Surface, SurfaceImpact};
use ss2_game::weapon_data::{nth_member, weapon_paths};
use ss2_physics::query::PhysMaterialId;
use ss2_sim::EntityId;

use super::*;

const STONE: &str = "Content/SeriousSam2/Databases/Materials/Stone.mat";
const POT: &str = "Content/SeriousSam2/Models/Generic/Objects/Pot_02/Pot.mdl";

#[test]
fn a_further_sound_cuts_the_oldest() {
    let mut audio = NullAudio::new();
    let mut voices = Voices::new(2);
    let sound = audio.resources().sound("Sounds/a.wav");
    for _ in 0..3 {
        voices.play(&mut audio, sound, &PlayParams::sfx());
    }
    assert_eq!(voices.playing(&audio), 2);
    assert_eq!(audio.playing_count(), 2);
}

/// T03-099: what was read behind the loading screen is not read again as the model breaks. There is no file here.
#[test]
fn a_model_prepared_ahead_is_heard_breaking_without_its_file() {
    let sound = DestructionSound {
        sound: "Sounds/crash.wav".into(),
        volume: 1.0,
        pitch: 1.0,
        variation: 0.0,
        hot_spot: 5.0,
        fall_off: 50.0,
    };
    let config = DestructionConfig {
        platform_mask: 1,
        particles: Vec::new(),
        sounds: vec![sound],
        debris: Vec::new(),
        shakers: Vec::new(),
    };
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut audio = NullAudio::new();
    let mut fight = FightAudio::new(Vec::new());
    fight.prepare_break(&mut audio, &vfs, "Models/Crate.mdl", Some(&config));
    for (model, heard) in [("models/other.mdl", 0), ("models/crate.mdl", 1)] {
        let broke = WorldSound::Broke {
            model: model.into(),
            position: Vec3::X,
        };
        fight.world(&mut audio, &vfs, &[broke]);
        assert_eq!(audio.playing_count(), heard, "{model}");
    }
}

/// The projectile file weapon `index` shoots.
fn projectile_of(vfs: &dyn Vfs, index: u16) -> ProjectileSource {
    let (path, _) = weapon_paths(index).unwrap();
    let ep = ss2_format_ep::EntityParams::from_bytes(&vfs.read(&path).unwrap()).unwrap();
    let file = nth_member(&ep.root, "SBaseWeaponParams", 21)
        .and_then(ss2_format_ep::ParamValue::as_file)
        .expect("the weapon names a projectile");
    ProjectileSource::of(file)
}

/// The retail files (data-gated): a rocket flies with its loop, bursts with its explosion, a
/// pellet on stone, a pot that breaks and a puppet that explodes are heard.
#[test]
fn the_retail_fight_is_heard() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut fight = FightAudio::new(vec![STONE.to_owned()]);
    let rocket = projectile_of(&vfs, 6);
    let view = ProjectileView {
        id: ProjectileId(1),
        source: rocket,
        position: Vec3::new(1.0, 2.0, 3.0),
        velocity: Vec3::X,
        fire_power: 0.0,
        facing: Vec3::X,
        age: 0.0,
        homing: false,
        turned: ss2_core::math::Quat::IDENTITY,
        touched_at: None,
    };
    fight.fight(&mut audio, &vfs, &[], &[view]);
    assert_eq!(fight.playing(&audio), [0, 0, 1, 0], "the rocket's loop");

    let burst = CombatFx::Burst(ProjectileBurst {
        id: ProjectileId(1),
        source: rocket,
        fire_power: 0.0,
        position: view.position,
        direction: Vec3::X,
        contact: None,
    });
    fight.fight(&mut audio, &vfs, &[burst], &[]);
    assert_eq!(
        fight.playing(&audio),
        [1, 0, 0, 0],
        "the loop ends in a bang"
    );

    let pellet = CombatFx::Impact(SurfaceImpact {
        surface: Surface::World(PhysMaterialId(1)),
        point: Vec3::ZERO,
        normal: Vec3::Y,
        direction: Vec3::NEG_Y,
    });
    let pellets = vec![pellet; 8];
    fight.fight(&mut audio, &vfs, &pellets, &[]);
    assert_eq!(fight.playing(&audio)[3], IMPACTS_PER_FRAME);

    fight.world(
        &mut audio,
        &vfs,
        &[WorldSound::Broke {
            model: POT.to_owned(),
            position: Vec3::ZERO,
        }],
    );
    let broke = fight.playing(&audio)[1];
    assert!(broke > 0, "the pot");

    let spawned = WorldSound::Spawned {
        sound: "Content/SeriousSam2/Sounds/Vehicles/SpawnPods/SpawnGround03.wav".to_owned(),
        position: Vec3::ZERO,
    };
    fight.world(&mut audio, &vfs, &[spawned]);
    assert_eq!(fight.spawning(&audio), 1);

    let hatched = WorldSound::Delivered {
        projectile:
            "Content/SeriousSam2/Databases/GenericProjectiles/Spawning_projectiles/SpawnEgg.ep"
                .to_owned(),
        position: Vec3::ZERO,
    };
    fight.world(&mut audio, &vfs, &[hatched]);
    assert_eq!(fight.spawning(&audio), 2, "the egg's burst");

    let death = CombatFx::Death(DeathBurst {
        entity: EntityId::new(1, 0),
        params_path: "Content/SeriousSam2/Databases/Puppets/Enemies/SciFi_Grunt.ep".to_owned(),
        transform: Mat4::IDENTITY,
        stretch: 1.0,
        impulse: 0.0,
        up_ratio: 0.0,
        hotspot: 0.0,
        falloff: 0.0,
    });
    fight.fight(&mut audio, &vfs, &[death], &[]);
    assert!(fight.playing(&audio)[0] > 1, "the soldier's burst");

    // T09-206: the hand grenade's launch sound and bang.
    let grenade = ss2_game::hand_grenade::HandGrenade::load(&vfs).unwrap();
    let grenade = grenade.class.source;
    let mut fight = FightAudio::new(Vec::new());
    let thrown = ProjectileView {
        id: ProjectileId(2),
        source: grenade,
        ..view
    };
    fight.fight(&mut audio, &vfs, &[], &[thrown]);
    assert_eq!(fight.playing(&audio)[2], 1, "the launch");
    let bang = CombatFx::Burst(ProjectileBurst {
        id: ProjectileId(2),
        source: grenade,
        fire_power: 0.0,
        position: view.position,
        direction: Vec3::X,
        contact: None,
    });
    fight.fight(&mut audio, &vfs, &[bang], &[]);
    assert_eq!(fight.playing(&audio), [1, 0, 0, 0], "the bang");
}

/// T06-004: an event's empty slots are drawn like the others and play nothing.
#[test]
fn an_empty_slot_is_as_likely_as_its_weight() {
    let mut audio = NullAudio::new();
    let choices: Choices = vec![(
        audio.resources().sound("Sounds/taunt.wav"),
        Alternative {
            path: "Sounds/taunt.wav".into(),
            weight: 1,
            volume: 1.0,
            pitch: 1.0,
            variation: 0.0,
            looped: false,
            front_blend: false,
        },
    )];
    let mut rng = SoundRng::new(7);
    let heard = (0..1000)
        .filter(|_| choose_or_silence(&choices, 3, &mut rng).is_some())
        .count();
    assert!((200..300).contains(&heard), "{heard} of 1000");
    assert!((0..100).all(|_| choose(&choices, &mut rng).is_some()));
}

#[test]
fn a_dust_projectile_raises_the_materials_dust_on_the_world_only() {
    let contact = ss2_game::combat_fx::ProjectileContact {
        point: Vec3::new(1.0, 0.0, 0.0),
        normal: Vec3::Y,
        material: PhysMaterialId(1),
        collider: None,
    };
    let burst = |contact| ProjectileBurst {
        id: ProjectileId(1),
        source: ProjectileSource::of("Databases/Projectiles/A.ep"),
        fire_power: 0.0,
        position: Vec3::ZERO,
        direction: Vec3::NEG_Y,
        contact,
    };
    let dust = dust_of(&burst(Some(contact)), "Dust").expect("the floor raises dust");
    assert_eq!(dust.event, "Dust");
    assert_eq!(dust.impact.surface, Surface::World(PhysMaterialId(1)));
    assert!(dust_of(&burst(Some(contact)), "").is_none());
    assert!(dust_of(&burst(None), "Dust").is_none(), "open air");
    // `msr_fDustHotSpot`, `msr_fDustFallOff`: not the bullet's 30 m.
    assert_eq!(DUST_RANGE, (1.0, 20.0));
}

fn taught(path: &str, looped: bool) -> [Alternative; 1] {
    [Alternative {
        path: path.to_owned(),
        weight: 1,
        volume: 1.0,
        pitch: 1.0,
        variation: 0.0,
        looped,
        front_blend: false,
    }]
}

/// T06-069: a rocket sounds until it bursts (its file is 0.9 s long), as its scheme says; a grenade's launch is heard once.
#[test]
fn a_flying_sound_loops_when_the_scheme_says_so() {
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut fight = FightAudio::new(Vec::new());
    let mut table = BTreeMap::new();
    for (model, looped) in [("rocket.mdl", true), ("grenade.mdl", false)] {
        fight
            .book
            .teach(&mut audio, model, TRAIL_EVENT, &taught("fly.wav", looped));
        let range = SPAWN_RANGE;
        table.insert(
            ProjectileSource::of(model),
            ProjectileSounds {
                model: model.to_owned(),
                flying: range,
                explosion: range,
                surface_event: String::new(),
            },
        );
    }
    fight.projectiles = Some(table);
    let view = |id, model| ProjectileView {
        id: ProjectileId(id),
        source: ProjectileSource::of(model),
        position: Vec3::ZERO,
        velocity: Vec3::X,
        fire_power: 0.0,
        facing: Vec3::X,
        age: 0.0,
        homing: false,
        turned: ss2_core::math::Quat::IDENTITY,
        touched_at: None,
    };
    let live = [view(1, "rocket.mdl"), view(2, "grenade.mdl")];
    fight.fight(&mut audio, &vfs, &[], &live);
    let looped = |fight: &FightAudio, id| {
        let voice = fight.flying[&ProjectileId(id)].unwrap();
        audio.voice(voice).unwrap().1.looped
    };
    assert_eq!((looped(&fight, 1), looped(&fight, 2)), (true, false));
}

/// T06-069: a barrel has no sound in its destruction configuration: what is heard of its break is its scheme's.
#[test]
fn a_break_plays_what_the_models_scheme_has_for_it() {
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut fight = FightAudio::new(Vec::new());
    let blast = taught("blast.wav", false);
    fight
        .book
        .teach(&mut audio, "barrel.mdl", DESTRUCTION_EVENT, &blast);
    fight
        .book
        .teach(&mut audio, "pot.mdl", DESTRUCTION_EVENT, &[]);
    for model in ["barrel.mdl", "pot.mdl"] {
        fight.destruction.insert(model.to_owned(), Vec::new());
    }
    let broke = |model: &str| WorldSound::Broke {
        model: model.to_owned(),
        position: Vec3::X,
    };
    fight.world(&mut audio, &vfs, &[broke("pot.mdl")]);
    assert_eq!(audio.playing_count(), 0);
    fight.world(&mut audio, &vfs, &[broke("barrel.mdl")]);
    let voice = fight.breaks.playing[0];
    let at = audio.voice(voice).unwrap().1.spatial.unwrap();
    assert_eq!(
        (at.position, at.min_distance, at.max_distance),
        (Vec3::X, 5.0, 75.0)
    );
}

/// T06-069: a sound that has ended takes no place, so nothing that still plays is cut for the next one.
#[test]
fn only_a_full_pool_cuts_the_oldest_that_plays() {
    let mut audio = NullAudio::new();
    let sound = audio.resources().sound("a.wav");
    let mut voices = Voices::new(2);
    let mut play = |audio: &mut NullAudio| {
        voices.play(audio, sound, &PlayParams::sfx());
        *voices.playing.last().unwrap()
    };
    let long = play(&mut audio);
    for _ in 0..5 {
        let short = play(&mut audio);
        assert!(audio.end_voice(short));
        assert!(audio.is_playing(long));
    }
    let second = play(&mut audio);
    let third = play(&mut audio);
    assert!(!audio.is_playing(long), "no room: the oldest goes");
    assert!(audio.is_playing(second) && audio.is_playing(third));
}

/// A debris effect that throws one piece of `model` up and sideways, which lives `life` seconds.
fn throw_of(model: &str, life: f32) -> ss2_format_mdl::DestructionDebris {
    ss2_format_mdl::DestructionDebris {
        alternatives: vec![ss2_format_mdl::WeightedDebris {
            weight: 1,
            model: model.to_owned(),
            stretch: [1.0, 1.0],
            speed: [6.0, 6.0],
            direction: Vec3::new(1.0, 1.0, 0.0),
            fixed_direction: true,
            disturbance: [[0.0; 2]; 3],
            spin: [90.0, 90.0],
            life: [life, life],
            trail: None,
            toughness: 4,
            explode_on_timer: false,
            collision: 3,
        }],
        translation: Vec3::new(0.0, 2.0, 0.0),
        rotation: ss2_core::math::Quat::IDENTITY,
        bone: String::new(),
        spread: ss2_format_mdl::Spread::Point,
        transfer_velocity: false,
    }
}

/// A floor at height 0.
fn floor() -> ss2_physics::query::QueryWorld {
    let corners = [
        Vec3::new(-100.0, 0.0, -100.0),
        Vec3::new(-100.0, 0.0, 100.0),
        Vec3::new(100.0, 0.0, 100.0),
        Vec3::new(100.0, 0.0, -100.0),
    ];
    let mesh = ss2_physics::spatial::TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut world = ss2_physics::query::QueryWorld::new();
    world.set_static(mesh, vec![Default::default(); 2]).unwrap();
    world
}

/// One piece of `model`, thrown from a model that broke at the origin.
fn thrown(model: &str, life: f32) -> ss2_game::debris::Debris {
    let mut debris = ss2_game::debris::Debris::default();
    let at = ss2_game::debris::ModelBreak::new(
        "machine.mdl".into(),
        Vec3::ZERO,
        ss2_core::math::Quat::IDENTITY,
        1.0,
    );
    debris.spawn(&throw_of(model, life), &at);
    debris
}

/// T09-908: a piece whose model's scheme has a `Flying` sound sounds as it flies, from where it is, and is quiet once it
/// lands; a piece without one is silent.
#[test]
fn a_thrown_piece_sounds_while_it_is_in_the_air() {
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut fight = FightAudio::new(Vec::new());
    fight.book.teach(
        &mut audio,
        "can.mdl",
        TRAIL_EVENT,
        &taught("rattle.wav", true),
    );
    fight.book.teach(&mut audio, "plank.mdl", TRAIL_EVENT, &[]);
    let (world, gravity) = (floor(), Vec3::new(0.0, -20.0, 0.0));

    let plank = thrown("plank.mdl", 20.0);
    fight.follow_pieces(&mut audio, &vfs, plank.pieces());
    assert_eq!(audio.playing_count(), 0, "a plank has no sound of its own");
    // The same ids come again from another `Debris`: another game.
    fight.follow_pieces(&mut audio, &vfs, &[]);

    let mut debris = thrown("can.mdl", 20.0);
    fight.follow_pieces(&mut audio, &vfs, debris.pieces());
    assert_eq!(fight.pieces_playing(&audio), 1, "the can rattles");
    let voice = fight.piece_voice(debris.pieces()[0].id).unwrap();
    assert!(audio.voice(voice).unwrap().1.looped);

    let mut last = debris.pieces()[0].position;
    for _ in 0..4 {
        debris.step(&world, gravity, 0.05);
        fight.follow_pieces(&mut audio, &vfs, debris.pieces());
    }
    let heard_at = audio.voice(voice).unwrap().1.spatial.unwrap().position;
    assert!((heard_at - debris.pieces()[0].position).length() < 1e-4);
    assert!((heard_at - last).length() > 0.5, "the sound moved with it");
    last = heard_at;
    assert!(last.is_finite());

    let mut steps = 0;
    while debris
        .pieces()
        .first()
        .is_some_and(|p| p.flying().is_some())
        && steps < 400
    {
        debris.step(&world, gravity, 0.05);
        steps += 1;
    }
    assert!(debris.pieces()[0].flying().is_none(), "it landed");
    fight.follow_pieces(&mut audio, &vfs, debris.pieces());
    assert_eq!(audio.playing_count(), 0, "it lands quiet");
    assert!(fight.pieces.is_empty());
}

/// T09-908: no rattle is left looping: a piece that is taken away in the air (its time, the limit, a load) ends it too.
#[test]
fn a_piece_that_is_taken_away_in_the_air_stops_sounding() {
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut fight = FightAudio::new(Vec::new());
    fight.book.teach(
        &mut audio,
        "can.mdl",
        TRAIL_EVENT,
        &taught("rattle.wav", true),
    );
    let (world, gravity) = (floor(), Vec3::new(0.0, -20.0, 0.0));

    // Its time is up before it comes down.
    let mut debris = thrown("can.mdl", 0.2);
    fight.follow_pieces(&mut audio, &vfs, debris.pieces());
    assert_eq!(audio.playing_count(), 1);
    for _ in 0..8 {
        debris.step(&world, gravity, 0.05);
    }
    assert!(debris.pieces().is_empty(), "its time was up");
    fight.follow_pieces(&mut audio, &vfs, debris.pieces());
    assert_eq!(audio.playing_count(), 0);

    // The limit takes it, or a game is loaded: it is no longer among the pieces.
    let debris = thrown("can.mdl", 20.0);
    fight.follow_pieces(&mut audio, &vfs, debris.pieces());
    assert_eq!(audio.playing_count(), 1);
    fight.follow_pieces(&mut audio, &vfs, &[]);
    assert_eq!(audio.playing_count(), 0);
    assert!(fight.pieces.is_empty());
}

/// T09-908: a hail of pieces cannot fill the mixer. (T09-911: the ones that wait for a voice get one as it frees.)
#[test]
fn only_so_many_flying_pieces_sound() {
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut fight = FightAudio::new(Vec::new());
    fight.book.teach(
        &mut audio,
        "can.mdl",
        TRAIL_EVENT,
        &taught("rattle.wav", true),
    );
    let mut debris = ss2_game::debris::Debris::default();
    let at = ss2_game::debris::ModelBreak::new(
        "machine.mdl".into(),
        Vec3::ZERO,
        ss2_core::math::Quat::IDENTITY,
        1.0,
    );
    for _ in 0..(MAX_FLYING_PIECES + 6) {
        debris.spawn(&throw_of("can.mdl", 20.0), &at);
    }
    fight.follow_pieces(&mut audio, &vfs, debris.pieces());
    assert_eq!(audio.playing_count(), MAX_FLYING_PIECES);
    fight.follow_pieces(&mut audio, &vfs, &[]);
    assert_eq!(audio.playing_count(), 0);
}

/// `count` cans, thrown together from a model that broke at the origin.
fn cans(count: usize) -> ss2_game::debris::Debris {
    let mut debris = ss2_game::debris::Debris::default();
    let at = ss2_game::debris::ModelBreak::new(
        "machine.mdl".into(),
        Vec3::ZERO,
        ss2_core::math::Quat::IDENTITY,
        1.0,
    );
    for _ in 0..count {
        debris.spawn(&throw_of("can.mdl", 20.0), &at);
    }
    debris
}

/// T09-911: a piece that came while every voice was taken sounds as soon as one is free, the oldest waiting first, and
/// the cap holds.
#[test]
fn a_piece_that_waited_for_a_voice_gets_the_one_that_frees() {
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut fight = FightAudio::new(Vec::new());
    fight.book.teach(
        &mut audio,
        "can.mdl",
        TRAIL_EVENT,
        &taught("rattle.wav", true),
    );
    let debris = cans(MAX_FLYING_PIECES + 6);
    let all = debris.pieces();
    fight.follow_pieces(&mut audio, &vfs, all);
    assert_eq!(audio.playing_count(), MAX_FLYING_PIECES);
    let late = &all[MAX_FLYING_PIECES..];
    assert!(late.iter().all(|p| fight.piece_voice(p.id).is_none()));

    // Nothing frees: the ones waiting go on waiting, and the cap holds.
    fight.follow_pieces(&mut audio, &vfs, all);
    assert_eq!(audio.playing_count(), MAX_FLYING_PIECES);

    // Four land (or end): the four oldest of the waiting six sound, the last two still wait.
    fight.follow_pieces(&mut audio, &vfs, &all[4..]);
    assert_eq!(audio.playing_count(), MAX_FLYING_PIECES);
    for (n, piece) in late.iter().enumerate() {
        assert_eq!(fight.piece_voice(piece.id).is_some(), n < 4, "piece {n}");
    }

    // The others carry on sounding and are not started again.
    fight.follow_pieces(&mut audio, &vfs, &all[4..]);
    assert_eq!(audio.playing_count(), MAX_FLYING_PIECES);

    // All but the two still waiting go: they sound now.
    fight.follow_pieces(&mut audio, &vfs, &all[all.len() - 2..]);
    assert_eq!(audio.playing_count(), 2);
    assert!(
        all[all.len() - 2..]
            .iter()
            .all(|p| fight.piece_voice(p.id).is_some())
    );
    fight.follow_pieces(&mut audio, &vfs, &[]);
    assert_eq!(audio.playing_count(), 0);
}

/// T09-911: a piece whose model has no flying sound does not take a voice from one that has, and does not keep one
/// waiting.
#[test]
fn a_quiet_piece_holds_no_voice_and_is_not_asked_again() {
    let mut audio = NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut fight = FightAudio::new(Vec::new());
    fight.book.teach(
        &mut audio,
        "can.mdl",
        TRAIL_EVENT,
        &taught("rattle.wav", true),
    );
    fight.book.teach(&mut audio, "plank.mdl", TRAIL_EVENT, &[]);
    let mut debris = thrown("plank.mdl", 20.0);
    let at = ss2_game::debris::ModelBreak::new(
        "machine.mdl".into(),
        Vec3::ZERO,
        ss2_core::math::Quat::IDENTITY,
        1.0,
    );
    for _ in 0..MAX_FLYING_PIECES {
        debris.spawn(&throw_of("can.mdl", 20.0), &at);
    }
    fight.follow_pieces(&mut audio, &vfs, debris.pieces());
    assert_eq!(audio.playing_count(), MAX_FLYING_PIECES);
    assert!(fight.piece_voice(debris.pieces()[0].id).is_none());
}

/// A file system that counts the files opened.
struct CountingVfs(ss2_vfs::MemoryVfs, std::sync::atomic::AtomicUsize);

impl ss2_vfs::Vfs for CountingVfs {
    fn stat(&self, path: &ss2_vfs::VfsPath) -> ss2_core::Result<ss2_vfs::Stat> {
        self.0.stat(path)
    }

    fn open(&self, path: &ss2_vfs::VfsPath) -> ss2_core::Result<Box<dyn ss2_vfs::ReadSeek>> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.0.open(path)
    }

    fn list(&self, dir: &ss2_vfs::VfsPath) -> ss2_core::Result<Vec<ss2_vfs::DirEntry>> {
        self.0.list(dir)
    }
}

/// T09-911: a piece whose model was not asked for at the level's load stays quiet, and no file is read in play to find
/// out.
#[test]
fn a_piece_that_was_not_prepared_reads_no_file_in_play() {
    let mut audio = NullAudio::new();
    let vfs = CountingVfs(ss2_vfs::MemoryVfs::new(), 0.into());
    let mut fight = FightAudio::new(Vec::new());
    fight.book.teach(
        &mut audio,
        "can.mdl",
        TRAIL_EVENT,
        &taught("rattle.wav", true),
    );
    let mut debris = thrown("tooth.mdl", 20.0);
    let at = ss2_game::debris::ModelBreak::new(
        "machine.mdl".into(),
        Vec3::ZERO,
        ss2_core::math::Quat::IDENTITY,
        1.0,
    );
    debris.spawn(&throw_of("can.mdl", 20.0), &at);
    for _ in 0..3 {
        fight.follow_pieces(&mut audio, &vfs, debris.pieces());
    }
    let opened = vfs.1.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(opened, 0, "the tooth's file was opened in play");
    assert_eq!(audio.playing_count(), 1, "the can still rattles");
}
