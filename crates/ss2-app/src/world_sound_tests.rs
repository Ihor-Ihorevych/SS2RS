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
    fight.prepare_break(&mut audio, "Models/Crate.mdl", Some(&config));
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
