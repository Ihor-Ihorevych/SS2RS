//! Nothing that play does for the first time reads a file in the frame it is done (T03-109). The archives of these tests
//! are empty: a read that finds nothing is counted like any other ([`crate::frame_reads`]), and what was read beforehand,
//! be it that there was nothing, is not asked for again.

use std::time::{Duration, Instant};

use ss2_game::combat_fx::{BulletTrail, CombatFx, PROP_LAND_EVENT, Surface};
use ss2_game::weapon_data::WeaponData;
use ss2_vfs::MemoryVfs;

use super::*;
use crate::frame_reads::{self, Watched};

const SNIPER: u16 = 13;

fn empty() -> Watched {
    Watched(Arc::new(MemoryVfs::new()))
}

/// What `frame` asks the archives for on this thread, as a frame of play.
fn reads(frame: impl FnOnce()) -> u32 {
    frame_reads::arm(true);
    frame();
    frame_reads::take().count
}

fn some_weapon() -> WeaponData {
    WeaponData {
        timing: Default::default(),
        ammo_kind: None,
        ammo_cap: 0,
        ammo_cost: 0,
        fuse_duration: None,
        double_fire_delay: 0.0,
    }
}

/// Without the threads the frame that took the weapon out read, unpacked and uploaded it: 60 ms for the Uzis.
#[test]
fn a_weapon_nobody_foresaw_is_read_by_a_thread_and_not_drawn_until_it_is() {
    let _guard = crate::test_frames::gpu_guard();
    let Ok(mut renderer) = Renderer::new_offscreen((64, 64)) else {
        return;
    };
    let vfs = empty();
    let mut puppets = PuppetModelCache::new();
    let mut weapons = WeaponDataCache::new(false);
    let mut views = ViewModelCache::default();
    // Its numbers are the level's to read, whoever has it.
    weapons.insert(SNIPER, some_weapon());
    let mut late = LateSteps::new(Arc::new(empty()), true);
    let mut owned = OwnedWeapons::EMPTY;
    owned.insert(SNIPER);

    let asked = reads(|| late.ask(owned, &views));
    assert_eq!(asked, 0, "the frame that is told of it");
    assert!(late.coming(SNIPER) && late.coming_in_hand(SNIPER));

    let start = Instant::now();
    let mut steps = Vec::new();
    while !late.waiting.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(60), "never read");
        let before = late.waiting.len();
        let read = reads(|| late.step(&mut renderer, &vfs, &mut puppets, &mut weapons, &mut views));
        assert_eq!(read, 0, "a frame that takes what was read");
        steps.push(before - late.waiting.len());
    }
    assert!(steps.iter().all(|taken| *taken <= 1), "one a frame");
    assert!(!late.coming(SNIPER) && !late.coming_in_hand(SNIPER));
    assert!(views.knows(SNIPER) && late.ahead.is_none());
    // And then neither is his body's grip on it.
    let grip = reads(|| puppets.read_tools(&vfs, SNIPER));
    assert_eq!(grip, 0);
    assert_eq!(reads(|| late.ask(owned, &views)), 0);
    assert!(late.waiting.is_empty(), "asked for once");
}

/// The seventeen megabytes of a weapon's pictures went to the graphics card in one frame, which took 30 ms.
#[test]
fn a_frame_sends_a_megabyte_of_pictures_and_then_the_next_one_does() {
    let _guard = crate::test_frames::gpu_guard();
    let Ok(mut renderer) = Renderer::new_offscreen((64, 64)) else {
        return;
    };
    let picture = |of: u8, side: u32| TextureData {
        width: side,
        height: side,
        mips: vec![vec![of; (side * side * 4) as usize]],
        ..TextureData::solid([of; 4])
    };
    // Two of a quarter of a megabyte, one of four, one more.
    let all = [
        picture(1, 256),
        picture(2, 256),
        picture(3, 1024),
        picture(4, 256),
    ];
    let all: Vec<&TextureData> = all.iter().collect();
    let mut sent = 0;
    assert!(send_pictures(&mut renderer, &all, &mut sent));
    assert_eq!(sent, 3, "the one that goes over the limit is the last");
    assert!(send_pictures(&mut renderer, &all, &mut sent));
    assert_eq!(sent, 4);
    assert!(
        !send_pictures(&mut renderer, &all, &mut sent),
        "all of them"
    );
    // The step's own upload finds them.
    ss2_render::made::take();
    for picture in &all {
        renderer.create_texture(picture).unwrap();
    }
    assert_eq!(ss2_render::made::take().textures, 0);
}

#[test]
fn without_archives_to_read_from_nothing_is_awaited() {
    let mut late = LateSteps::default();
    late.ask(
        OwnedWeapons::from_bits(u32::MAX),
        &ViewModelCache::default(),
    );
    assert!(!late.coming(SNIPER) && !late.coming_in_hand(SNIPER));
}

#[test]
fn the_first_zoom_and_the_first_bomb_read_nothing() {
    let vfs = empty();
    assert!(reads(|| drop(Numbers::read(&vfs))) > 0);
    let numbers = Numbers::read(&vfs);
    let read = reads(|| {
        assert!(numbers.zoom().is_none());
        assert_eq!(numbers.glare(), SeriousBombGlare::retail());
    });
    assert_eq!(read, 0);
}

#[test]
fn the_first_bullet_reads_no_tracer() {
    let _guard = crate::test_frames::gpu_guard();
    let Ok(mut renderer) = Renderer::new_offscreen((64, 64)) else {
        return;
    };
    let vfs = empty();
    let mut tracers = crate::tracers::Tracers::default();
    // The first frame of the level, under the loading screen: nobody has fired.
    assert!(tracers.runs(&mut renderer, &vfs, 0.0).is_empty());
    let trail = |moving| {
        CombatFx::Trail(BulletTrail {
            start: Default::default(),
            direction: ss2_core::math::Vec3::NEG_Z,
            length: 20.0,
            moving,
        })
    };
    tracers.take(&[trail(false), trail(true)], 1.0);
    let read = reads(|| assert_eq!(tracers.runs(&mut renderer, &vfs, 1.05).len(), 2));
    assert_eq!(read, 0);
}

/// The picture of a flash, of its smoke and of a beam came to the card with the first shot.
#[test]
fn a_weapon_s_first_shot_reads_no_picture() {
    let _guard = crate::test_frames::gpu_guard();
    let Ok(mut renderer) = Renderer::new_offscreen((64, 64)) else {
        return;
    };
    let vfs = empty();
    let mut pictures = std::collections::BTreeMap::new();
    let mut prepared = crate::load_ahead::Prepared::default();
    let plan = reads(|| crate::particles_view::plan_picture(&vfs, "Smoke.tex", &mut prepared));
    assert_eq!(plan, 1, "by a thread");
    let read = reads(|| {
        prepared.scope(|| {
            crate::particles_view::picture(&mut pictures, &mut renderer, Some(&vfs), "smoke.tex")
        });
    });
    assert_eq!(read, 0, "the step that uploads it");
}

/// The gun of a body before the camera, with its flashes and the beam: the sniper in a cut-scene was read in the frame
/// it was first seen, and a beam in the frame it first shone.
#[test]
fn a_gun_in_a_body_s_hands_reads_nothing_when_it_is_seen() {
    let _guard = crate::test_frames::gpu_guard();
    let Ok(mut renderer) = Renderer::new_offscreen((64, 64)) else {
        return;
    };
    let vfs = empty();
    let mut cache = PuppetModelCache::new();
    for weapon in [SNIPER, ss2_game::beam_gun::BEAM_GUN] {
        let mut prepared = crate::load_ahead::Prepared::default();
        let plan = reads(|| crate::puppet_render::plan_held(&vfs, weapon, &mut prepared));
        assert!(plan > 0, "by a thread");
        let mut held =
            || crate::puppet_render::preload_held(&mut renderer, &vfs, &mut cache, weapon);
        let read = reads(|| {
            prepared.scope(&mut held);
        });
        assert_eq!(read, 0, "the step that uploads {weapon}");
        assert_eq!(reads(held), 0, "the frame that shows {weapon}");
    }
}

/// A platform's slab was read, in the two parts it is then drawn in, in the frame it first swung.
#[test]
fn a_platform_s_parts_are_read_by_a_thread() {
    let _guard = crate::test_frames::gpu_guard();
    let Ok(mut renderer) = Renderer::new_offscreen((64, 64)) else {
        return;
    };
    let vfs = empty();
    let mut cache = crate::item_render::ItemModelCache::new();
    let mut prepared = crate::load_ahead::Prepared::default();
    let plan = reads(|| {
        crate::item_render::plan_parted(&vfs, "Platform.mdl", "Platform", &mut prepared);
    });
    assert_eq!(plan, 1, "by a thread");
    let read = reads(|| {
        prepared.scope(|| cache.load_parted(&mut renderer, &vfs, "platform.mdl", "Platform"));
    });
    assert_eq!(read, 0, "the step that uploads it");
    let read = reads(|| cache.load_parted(&mut renderer, &vfs, "platform.mdl", "Platform"));
    assert_eq!(read, 0, "the frame it swings");
}

/// A character that dives says an event of its scheme that no behaviour names: the scheme's files were read again.
#[test]
fn a_cry_nobody_foresaw_asks_for_no_file() {
    use crate::model_sounds::{event_alternatives, event_silence, whole};
    use ss2_format_mat::{SchemeRef, SoundScheme};
    let vfs = empty();
    let kept = SchemeRef::Embedded(Box::new(SoundScheme {
        events: Vec::new(),
        base: SchemeRef::External("Sounds/Npc/Female.scs".into()),
    }));
    let mut scheme = SchemeRef::None;
    assert_eq!(reads(|| scheme = whole(&vfs, kept, 0)), 1, "with the level");
    let read = reads(|| {
        assert!(event_alternatives(&vfs, &scheme, "DiveIn").is_empty());
        assert_eq!(event_silence(&vfs, &scheme, "DiveIn"), 0);
    });
    assert_eq!(read, 0, "the frame it dives");
}

/// The first breath in a cold level.
#[test]
fn a_first_breath_in_the_cold_asks_for_no_file() {
    let vfs = empty();
    let mut files = crate::particles_view::EffectFiles::new();
    crate::cold_breath::prepare(&mut files, &vfs);
    let mut breath = crate::cold_breath::ColdBreath::default();
    let mut system = ss2_particles::ParticleSystem::new(ss2_particles::SystemConfig::default());
    let read = reads(|| {
        let eyes = ss2_particles::Owner::default();
        assert!(
            breath
                .step(0.5, eyes, 0.1, &mut system, &mut files, &vfs)
                .is_some()
        );
    });
    assert_eq!(read, 0);
}

#[test]
fn a_hit_on_a_door_and_its_fall_ask_for_no_sound() {
    let vfs = empty();
    let mut audio = ss2_audio_api::NullAudio::new();
    let mut contacts = crate::weapon_loops::ContactAudio::new(Vec::new());
    let of = ("Door.mdl", Some("Wood.mat"));
    contacts.prepare_model(&mut audio, &vfs, of, &[PROP_LAND_EVENT]);
    let surface = Surface::Model("door.MDL".into());
    let read = reads(|| {
        contacts.play_at_volume(
            &mut audio,
            &vfs,
            &surface,
            PROP_LAND_EVENT,
            Default::default(),
            (1.0, 10.0),
            1.0,
        );
    });
    assert_eq!(read, 0);
}
