//! T08-080: the bytes of the events are pinned, so a new tag or a changed layout cannot go out without raising
//! [`LAYOUT`] (and with it the number two builds compare when they connect).

use super::*;

/// One event of every variant, `Option`s filled.
fn samples() -> Vec<NetEvent> {
    let p = Vec3::new(1.0, 2.0, 3.0);
    let s = || "a".to_owned();
    let slot = PlayerSlot(1);
    let surface = || NetSurface::World(3);
    let entity = EntityId::from_u64(1);
    vec![
        NetEvent::Message(s()),
        NetEvent::Sound { name: s(), at: p },
        NetEvent::Broke { model: s(), at: p },
        NetEvent::Spawned { sound: s(), at: p },
        NetEvent::Voice {
            entity: 1,
            sound: s(),
            at: p,
            volume: 0.5,
            pitch: 1.5,
            variation: 0.25,
        },
        NetEvent::Delivered {
            projectile: s(),
            at: p,
        },
        NetEvent::Click { sound: s(), at: p },
        NetEvent::PuppetSound {
            entity: 7,
            params_path: Some(s()),
            scheme: s(),
            at: p,
        },
        NetEvent::Burst {
            source: 7,
            fire_power: 0.5,
            at: p,
            direction: Vec3::X,
            contact: Some((p, Vec3::Y, 3)),
            velocity: Vec3::new(1.5, -2.0, 0.25),
        },
        NetEvent::Impact {
            surface: surface(),
            point: p,
            normal: Vec3::Y,
            direction: Vec3::X,
            seat: Some(slot),
        },
        NetEvent::Death {
            entity: 7,
            params_path: s(),
            transform: ss2_core::math::Mat4::IDENTITY,
            stretch: 1.0,
            impulse: 2.0,
            up_ratio: 3.0,
            hotspot: 4.0,
            falloff: 5.0,
            velocity: Vec3::new(1.5, -2.0, 0.25),
        },
        NetEvent::ModelBroke {
            model: s(),
            position: p,
            rotation: Quat::IDENTITY,
            stretch: 1.0,
            velocity: Vec3::new(1.5, -2.0, 0.25),
        },
        NetEvent::CorpseSink {
            position: p,
            size: 1.0,
        },
        NetEvent::ModelFlame { point: p },
        NetEvent::PuppetDied { id: 7 },
        NetEvent::PuppetHit { id: 7, heavy: true },
        NetEvent::PickedUp { slot, model: s() },
        NetEvent::ItemTaken {
            slot,
            effect: crate::items::ItemEffect::Health {
                amount: 10.0,
                fills_above_half: true,
            },
            full: true,
        },
        NetEvent::Chat {
            slot,
            text: "Hi".into(),
        },
        NetEvent::Ping {
            slot,
            at: p,
            enemy: true,
        },
        NetEvent::PlayerDied {
            slot,
            cause: DeathCause::Player(PlayerSlot(2)),
        },
        NetEvent::PlayerRespawned { slot },
        NetEvent::PlayerHurt {
            slot,
            amount: 5,
            from: Some(Vec3::X),
        },
        NetEvent::WeaponFired { slot, weapon: 2 },
        NetEvent::BombExploded { slot },
        NetEvent::Checkpoint,
        NetEvent::ChapterRestored { chapter: 7 },
        NetEvent::TeamOutOfLives,
        NetEvent::CameraStarted {
            camera: 7,
            clip: s(),
        },
        NetEvent::CameraEnded,
        NetEvent::LevelExit(s()),
        NetEvent::CampaignEnd(s()),
        NetEvent::Say(ScriptMessage {
            player: entity,
            speaker: Speaker::Player,
            sound: Some(s()),
            text: s(),
            stay: 1.0,
            jingle: Some(s()),
            clear: true,
            puppet: Some(entity),
        }),
        NetEvent::Roster(vec![(slot, s())]),
        NetEvent::Looks(vec![(slot, s())]),
        NetEvent::Difficulty(3),
        NetEvent::Music(crate::music::MusicSync {
            current: Some(1),
            slots: Default::default(),
        }),
        NetEvent::StaticSound(StaticSoundCommand::PlayOnceWait(entity, 1.0, 2.0)),
        NetEvent::StaticLoops(vec![7]),
        NetEvent::ToolFlew(crate::puppet_tools::FlungTool {
            model: s(),
            position: p,
            rotation: Quat::IDENTITY,
            stretch: 1.5,
            velocity: Vec3::X,
            spin: Vec3::Y,
            life: 4.0,
        }),
        NetEvent::PropSplash {
            point: p,
            stretch: 2.0,
        },
        NetEvent::Mission(MissionSync {
            objectives: vec![(7, 1, -1)],
            beacons: vec![7],
            icons: vec![7],
        }),
        NetEvent::ScriptClips(vec![NetClips {
            entity: 7,
            clips: vec![NetClip {
                clip: s(),
                mode: MacroAnimMode::Loop,
                start: 1,
                age: 1.0,
                offset: 2.0,
                seconds: Some(3.0),
                speed: 4.0,
            }],
        }]),
        NetEvent::PropLand {
            surface: surface(),
            point: p,
            normal: Vec3::Y,
            stretch: 1.0,
            strength: 0.5,
        },
        NetEvent::View {
            slot,
            yaw: 1.5,
            pitch: -0.5,
        },
        NetEvent::Effect {
            effect: s(),
            at: p,
            rotation: Quat::IDENTITY,
            stretch: 1.0,
            seat: None,
        },
        NetEvent::Touch {
            beam: true,
            surface: surface(),
            point: p,
            normal: Vec3::Y,
            direction: Vec3::X,
            seat: Some(slot),
        },
        NetEvent::Trail {
            start: p,
            direction: Vec3::X,
            length: 4.0,
            moving: true,
            seat: None,
        },
        NetEvent::Bubbles {
            at: p,
            rotation: Quat::IDENTITY,
            seat: Some(slot),
        },
        NetEvent::PuppetWater {
            params_path: s(),
            drown: true,
            at: p,
            rotation: Quat::IDENTITY,
        },
    ]
}

/// A new variant does not compile here: give it a sample above and raise [`LAYOUT`].
fn has_a_sample(event: &NetEvent) {
    match event {
        NetEvent::Message { .. }
        | NetEvent::Sound { .. }
        | NetEvent::Broke { .. }
        | NetEvent::Spawned { .. }
        | NetEvent::Voice { .. }
        | NetEvent::Delivered { .. }
        | NetEvent::Click { .. }
        | NetEvent::PuppetSound { .. }
        | NetEvent::Burst { .. }
        | NetEvent::Impact { .. }
        | NetEvent::Death { .. }
        | NetEvent::ModelBroke { .. }
        | NetEvent::CorpseSink { .. }
        | NetEvent::ModelFlame { .. }
        | NetEvent::PuppetDied { .. }
        | NetEvent::PuppetHit { .. }
        | NetEvent::PickedUp { .. }
        | NetEvent::ItemTaken { .. }
        | NetEvent::Chat { .. }
        | NetEvent::Ping { .. }
        | NetEvent::PlayerDied { .. }
        | NetEvent::PlayerRespawned { .. }
        | NetEvent::PlayerHurt { .. }
        | NetEvent::WeaponFired { .. }
        | NetEvent::BombExploded { .. }
        | NetEvent::Checkpoint
        | NetEvent::ChapterRestored { .. }
        | NetEvent::TeamOutOfLives
        | NetEvent::CameraStarted { .. }
        | NetEvent::CameraEnded
        | NetEvent::LevelExit { .. }
        | NetEvent::CampaignEnd { .. }
        | NetEvent::Say { .. }
        | NetEvent::Roster { .. }
        | NetEvent::Looks { .. }
        | NetEvent::Difficulty { .. }
        | NetEvent::Music { .. }
        | NetEvent::StaticSound { .. }
        | NetEvent::StaticLoops { .. }
        | NetEvent::ScriptClips { .. }
        | NetEvent::PropLand { .. }
        | NetEvent::ToolFlew { .. }
        | NetEvent::PropSplash { .. }
        | NetEvent::Effect { .. }
        | NetEvent::View { .. }
        | NetEvent::Touch { .. }
        | NetEvent::Trail { .. }
        | NetEvent::Bubbles { .. }
        | NetEvent::PuppetWater { .. }
        | NetEvent::Mission { .. } => {}
    }
}

#[test]
fn the_event_layout_is_pinned() {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut tags = std::collections::BTreeSet::new();
    for event in samples() {
        has_a_sample(&event);
        let bytes = event.encode();
        assert_eq!(NetEvent::decode(&bytes), Some(event));
        tags.insert(bytes[0]);
        for b in (bytes.len() as u32).to_le_bytes().into_iter().chain(bytes) {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    // The tags are numbered from 1 without holes, so none is missing a sample.
    let highest = *tags.last().unwrap();
    assert!((1..=highest).eq(tags.iter().copied()), "{tags:?}");
    assert_eq!(
        (LAYOUT, hash),
        (13, 0x8b61_9ff0_0808_09cb),
        "the bytes of the events changed: raise `LAYOUT` and pin the new pair"
    );
}
