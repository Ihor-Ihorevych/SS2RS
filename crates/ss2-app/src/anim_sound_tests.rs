use ss2_audio_api::{AudioCall, NullAudio};
use ss2_core::math::Vec3;

use super::*;

#[test]
fn each_event_is_passed_once_per_pass() {
    assert_eq!(passed(None, 0.0, false), (-LATE, 0.0));
    assert_eq!(passed(Some(0.2), 0.3, false), (0.2, 0.3));
    assert_eq!(passed(Some(0.9), 0.05, true), (0.9, 0.05), "wrapped");
    assert_eq!(passed(Some(0.5), 0.48, true), (0.5, 0.5), "slid back");
    assert_eq!(passed(Some(0.5), 0.0, false), (-LATE, 0.0), "restarted");
}

#[test]
fn a_plant_that_starts_by_itself_has_its_sounds_read_before_play() {
    const PLANT: &str = "Content/SeriousSam2/Models/Plant.mdl";
    let member = |v: &str| ss2_sim::RecordValue::Text(v.into());
    let record = ss2_sim::Record::new(1, "CStaticModelEntity")
        .member("CStaticModelProperties", "1", member(PLANT))
        .member("CStaticModelProperties", "8", member("Sway"));
    let mut world = GameplayWorld::new();
    world.spawn_records(&[record]);
    let mut anims = AnimAudio::new(Vec::new());
    anims.prepare(&mut NullAudio::new(), &ss2_vfs::MemoryVfs::new(), &world);
    assert!(anims.static_tables.contains_key(PLANT));
}

const GRUNT: &str = "Content/SeriousSam2/Databases/Puppets/Enemies/SciFi_Grunt.ep";

/// The retail files (data-gated): a soldier of the first level that starts an animation with a
/// sound event is heard, once.
#[test]
fn a_retail_soldier_s_animation_is_heard() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut anims = AnimAudio::new(Vec::new());
    anims.table(&mut audio, &vfs, GRUNT);
    let table = anims.tables[GRUNT]
        .as_ref()
        .expect("the soldier has sounds");
    let (clip, delay) = table
        .clips
        .iter()
        .find(|(name, _)| name.contains("fire"))
        .map(|(name, events)| (name.clone(), events[0].0))
        .expect("a firing animation with a sound");
    let id = EntityId::new(1, 0);
    let frame = |anims: &mut AnimAudio, audio: &mut NullAudio, phase| {
        let now = Playing {
            id,
            ep_path: GRUNT,
            clip: &clip,
            phase,
            looped: false,
            pass: 0,
            position: Vec3::ZERO,
            evil: true,
            alive: true,
            wading: None,
        };
        anims.hear(
            audio,
            &vfs,
            Vec3::ZERO,
            &|_| None,
            &|_, _| None,
            std::iter::once(now),
        );
    };
    frame(&mut anims, &mut audio, delay);
    assert_eq!(anims.playing(&audio), 1);
    frame(&mut anims, &mut audio, delay + 0.05);
    assert_eq!(anims.playing(&audio), 1);
}

/// The retail files (data-gated): a switch of the first level that a script plays is heard as it
/// moves and as it closes, and a soldier's foot comes down on the ground.
#[test]
fn a_retail_switch_and_footstep_are_heard() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut anims = AnimAudio::new(Vec::new());
    let switch = "Content/SeriousSam2/Models/Levels/01_Mdigbo/Objects/Switch/Switch.mdl";
    anims.static_table(&mut audio, &vfs, switch);
    let table = anims.static_tables[switch].as_ref().expect("it has sounds");
    let events = &table.clips["switch"];
    assert_eq!(events.len(), 2, "{events:?}");
    assert!((events[1].0 - 2.0).abs() < 0.05, "{events:?}");

    anims.table(&mut audio, &vfs, GRUNT);
    let grunt = anims.tables[GRUNT].as_ref().unwrap();
    assert!(
        grunt
            .clips
            .values()
            .flatten()
            .any(|(_, c, _)| matches!(c, AnimCue::Step(_))),
        "the soldier's walk has footsteps"
    );
    let ranges = grunt.ranges.ranges(true);
    assert_eq!((ranges.step.hot_spot, ranges.step.fall_off), (1.0, 25.0));
}

/// A puppet's footstep in water (T07-065): shallow water splashes at the surface, grown by the puppet's own
/// stretch, and the step on the ground does not; deeper than 0.6 of the body makes none.
#[test]
fn a_puppet_s_step_in_water_splashes_by_its_own_stretch() {
    use ss2_game::fluids::Wading;
    let dir = tempfile::tempdir().expect("a directory");
    let vfs = ss2_vfs::DirectoryVfs::new(dir.path()).expect("it mounts");
    let mut audio = NullAudio::new();
    let mut anims = AnimAudio::new(Vec::new());
    anims.tables.insert(
        "walker.ep".into(),
        Some(Table {
            model: "walker.mdl".into(),
            clips: BTreeMap::from([("walk".to_string(), vec![(0.1, AnimCue::Step(None), false)])]),
            ranges: PuppetSoundOverrides::default(),
            step_stretch: 2.5,
        }),
    );
    let step = |anims: &mut AnimAudio, audio: &mut NullAudio, wading, phase| {
        let now = Playing {
            id: EntityId::new(1, 0),
            ep_path: "walker.ep",
            clip: "walk",
            phase,
            looped: true,
            pass: 0,
            position: Vec3::new(4.0, 1.0, -2.0),
            evil: true,
            alive: true,
            wading,
        };
        anims.hear(
            audio,
            &vfs,
            Vec3::ZERO,
            &|_| None,
            &|_, _| None,
            std::iter::once(now),
        )
    };
    let wading = |ratio| {
        Some(Wading {
            surface: 1.4,
            ratio,
        })
    };
    // Each pass of the clip: first up to before the event, then past it.
    assert!(step(&mut anims, &mut audio, wading(0.3), 0.0).is_empty());
    let splashes = step(&mut anims, &mut audio, wading(0.3), 0.2);
    assert_eq!(
        splashes,
        [CombatFx::Wade {
            point: Vec3::new(4.0, 1.4, -2.0),
            stretch: 2.5
        }]
    );
    assert!(step(&mut anims, &mut audio, wading(0.9), 0.0).is_empty());
    assert!(
        step(&mut anims, &mut audio, wading(0.9), 0.2).is_empty(),
        "too deep"
    );
    assert!(step(&mut anims, &mut audio, None, 0.0).is_empty());
    assert!(
        step(&mut anims, &mut audio, None, 0.2).is_empty(),
        "dry: no ground here"
    );
}

const TURRET: &str = "Content/SeriousSam2/Databases/Puppets/Turrets/Turret_MachineGun.ep";

/// T09-233, the owner's report: the turret's shooting sounded too slow. Its `Fire` sound is a
/// 0.1 s loop (one shot), started by the looping `Fire` clip: it goes on, one shot each 0.1 s,
/// until the clip ends, and the clip at the end of the shooting plays the rattle's tail. Played
/// once a pass (0.2 s) it gave five shots a second for ten bullets.
#[test]
fn a_retail_turret_s_fire_loop_goes_on_until_its_clip_ends() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut audio = NullAudio::new();
    let mut anims = AnimAudio::new(Vec::new());
    let id = EntityId::new(1, 0);
    let frame = |anims: &mut AnimAudio, audio: &mut NullAudio, clip: &str, phase, looped| {
        let now = Playing {
            id,
            ep_path: TURRET,
            clip,
            phase,
            looped,
            pass: 0,
            position: Vec3::ZERO,
            evil: false,
            alive: true,
            wading: None,
        };
        anims.hear(
            audio,
            &vfs,
            Vec3::ZERO,
            &|_| None,
            &|_, _| None,
            std::iter::once(now),
        );
    };
    // Three passes of the clip (0.367 s long), each passing its sound event at 0.033 s.
    for _ in 0..3 {
        for step in 0..11 {
            frame(&mut anims, &mut audio, "Fire", step as f32 / 30.0, true);
        }
    }
    let started: Vec<_> = audio
        .calls()
        .iter()
        .filter_map(|c| match c {
            ss2_audio_api::AudioCall::Play { voice, .. } => Some(*voice),
            _ => None,
        })
        .collect();
    assert_eq!(started.len(), 1, "one loop for the whole shooting");
    let (_, params) = audio.voice(started[0]).expect("still playing");
    assert!(params.looped);
    // The shooting ends: the loop stops and the tail plays.
    frame(&mut anims, &mut audio, "Unprepare", 0.02, false);
    assert!(audio.voice(started[0]).is_none(), "the loop stopped");
    assert_eq!(audio.playing_count(), 1, "the tail");
}

/// A puppet's footstep on dry ground (T04-110) hands back the step effect of the material under it, at the foot that
/// comes down (T06-035), by its own
/// stretch, once a pass of the clip; with no known ground it hands back none.
#[test]
fn a_puppet_s_step_on_the_ground_raises_the_materials_step_effect() {
    let dir = tempfile::tempdir().expect("a directory");
    let vfs = ss2_vfs::DirectoryVfs::new(dir.path()).expect("it mounts");
    let mut audio = NullAudio::new();
    let mut anims = AnimAudio::new(Vec::new());
    anims.tables.insert(
        "walker.ep".into(),
        Some(Table {
            model: "walker.mdl".into(),
            clips: BTreeMap::from([(
                "walk".to_string(),
                vec![(0.1, AnimCue::Step(Some("FootL".into())), false)],
            )]),
            ranges: PuppetSoundOverrides::default(),
            step_stretch: 2.5,
        }),
    );
    let at = Vec3::new(4.0, 1.0, -2.0);
    let foot = Vec3::new(4.6, 1.1, -2.3);
    let step =
        |anims: &mut AnimAudio, audio: &mut NullAudio, ears: Vec3, ground: Option<u16>, phase| {
            let now = Playing {
                id: EntityId::new(1, 0),
                ep_path: "walker.ep",
                clip: "walk",
                phase,
                looped: true,
                pass: 0,
                position: at,
                evil: true,
                alive: true,
                wading: None,
            };
            anims.hear(
                audio,
                &vfs,
                ears,
                &|_| ground.map(PhysMaterialId),
                &|_, slot| (slot == "FootL").then_some(foot),
                std::iter::once(now),
            )
        };
    assert!(step(&mut anims, &mut audio, Vec3::ZERO, Some(3), 0.0).is_empty());
    let raised = step(&mut anims, &mut audio, Vec3::ZERO, Some(3), 0.2);
    let [CombatFx::Step { impact, stretch }] = raised.as_slice() else {
        panic!("one step effect: {raised:?}");
    };
    assert_eq!(impact.surface, Surface::World(PhysMaterialId(3)));
    assert_eq!((impact.point, impact.normal), (foot, Vec3::Y));
    assert_eq!(*stretch, 2.5);
    // No ground known: nothing; out of earshot, where the step is not played at all: nothing.
    assert!(step(&mut anims, &mut audio, Vec3::ZERO, None, 0.0).is_empty());
    assert!(step(&mut anims, &mut audio, Vec3::ZERO, None, 0.2).is_empty());
    assert!(
        step(
            &mut anims,
            &mut audio,
            Vec3::new(900.0, 0.0, 0.0),
            Some(3),
            0.0
        )
        .is_empty()
    );
    assert!(
        step(
            &mut anims,
            &mut audio,
            Vec3::new(900.0, 0.0, 0.0),
            Some(3),
            0.2
        )
        .is_empty()
    );
}

#[test]
fn a_first_pass_event_of_a_loop_is_heard_in_its_first_round_only() {
    // Plain spans of the first and a later round.
    assert!(in_first_pass(0.5, 0.4, 0.6, 0));
    assert!(!in_first_pass(0.5, 0.4, 0.6, 1));
    // The span that wraps into the second round: the event at the end still belongs to the first, the one at the
    // start does not.
    assert!(in_first_pass(0.95, 0.9, 0.05, 1));
    assert!(!in_first_pass(0.02, 0.9, 0.05, 1));
    assert!(!in_first_pass(0.95, 0.9, 0.05, 2));
    let pass = crate::puppet_render::pass_of;
    assert_eq!((pass(0.9, 1.0, true), pass(2.5, 1.0, true)), (0, 2));
    assert_eq!((pass(2.5, 1.0, false), pass(2.5, 0.0, true)), (0, 0));
}

/// A looping clip's event flagged "first pass only" sounds once; one without the flag every round.
#[test]
fn a_looping_puppet_clip_leaves_its_first_pass_events_out_of_later_rounds() {
    let mut anims = AnimAudio::new(Vec::new());
    let step = |name: &str| AnimCue::Step(Some(name.to_owned()));
    anims.tables.insert(
        GRUNT.to_owned(),
        Some(Table {
            model: String::new(),
            clips: BTreeMap::from([(
                "run".to_owned(),
                vec![(0.5, step("once"), true), (0.5, step("always"), false)],
            )]),
            ranges: PuppetSoundOverrides::default(),
            step_stretch: 1.0,
        }),
    );
    let mut heard = Vec::new();
    for (phase, pass) in [(0.4, 0), (0.6, 0), (0.4, 1), (0.6, 1)] {
        let now = Playing {
            id: EntityId::new(1, 0),
            ep_path: GRUNT,
            clip: "Run",
            phase,
            looped: true,
            pass,
            position: Vec3::ZERO,
            evil: true,
            alive: true,
            wading: None,
        };
        let asked = std::cell::RefCell::new(Vec::new());
        anims.hear(
            &mut NullAudio::new(),
            &ss2_vfs::MemoryVfs::new(),
            Vec3::ZERO,
            &|_| Some(PhysMaterialId(0)),
            &|_, slot| {
                asked.borrow_mut().push(slot.to_owned());
                None
            },
            std::iter::once(now),
        );
        heard.extend(asked.into_inner());
    }
    assert_eq!(heard, ["once", "always", "always"]);
}

/// T06-069: the turning walls of the jungle arena grind for as long as they turn; the sound was played once.
#[test]
fn a_looping_sound_of_a_static_models_clip_ends_with_the_clip() {
    let mut audio = ss2_audio_api::NullAudio::new();
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut anims = AnimAudio::new(Vec::new());
    let sound = |path: &str, looped| crate::model_sounds::Alternative {
        path: path.to_owned(),
        weight: 1,
        volume: 1.0,
        pitch: 1.0,
        variation: 0.0,
        looped,
        front_blend: false,
    };
    let (turn, thud) = ([sound("turn.wav", true)], [sound("thud.wav", false)]);
    anims.book.teach(&mut audio, "wall.mdl", "Rotate", &turn);
    anims.book.teach(&mut audio, "wall.mdl", "Thud", &thud);
    let at = |delay, event: &str| (delay, AnimCue::Scheme(event.to_owned()), false);
    let table = Table {
        model: "wall.mdl".to_owned(),
        clips: BTreeMap::from([("turn".to_owned(), vec![at(0.0, "Rotate"), at(1.0, "Thud")])]),
        ranges: PuppetSoundOverrides::default(),
        step_stretch: 1.0,
    };
    anims
        .static_tables
        .insert("wall.mdl".to_owned(), Some(table));
    let key = (EntityId::new(1, 0), "turn".to_owned());
    let mut before = None;
    let mut step = |audio: &mut ss2_audio_api::NullAudio, at| {
        let now = StaticClip {
            model: "wall.mdl",
            position: Vec3::ZERO,
            range: SoundRange {
                hot_spot: 10.0,
                fall_off: 50.0,
            },
            started: 5,
            at,
            length: Some(2.0),
            looped: false,
        };
        before = Some(anims.static_clip(audio, &vfs, &key, &now, before));
        let running = (!now.over()).then(|| key.clone());
        anims.end_static_loops(audio, &running.into_iter().collect());
        let loops = anims.static_loops.values().copied().collect::<Vec<_>>();
        (loops, audio.playing_count())
    };
    let (first, count) = step(&mut audio, 0.01);
    assert_eq!((first.len(), count), (1, 1));
    assert!(audio.voice(first[0]).unwrap().1.looped);
    let (same, count) = step(&mut audio, 1.5);
    assert_eq!(
        (same, count),
        (first, 2),
        "it goes on, and the thud beside it"
    );
    let (none, count) = step(&mut audio, 2.0);
    assert_eq!((none, count), (vec![], 1), "the wall stands still");
}

/// A puppet kind whose clips `Roar` and `Fire` each have a sound at 0.1 s: one of its own voice, one of any source.
fn roarer(audio: &mut NullAudio) -> AnimAudio {
    let mut anims = AnimAudio::new(Vec::new());
    let clip = |cue| vec![(0.1, cue, false)];
    anims.tables.insert(
        "roarer.ep".into(),
        Some(Table {
            model: "roarer.mdl".into(),
            clips: BTreeMap::from([
                ("roar".into(), clip(AnimCue::Voice("Roar".into()))),
                ("fire".into(), clip(AnimCue::Scheme("Fire".into()))),
            ]),
            ranges: PuppetSoundOverrides::default(),
            step_stretch: 1.0,
        }),
    );
    for event in ["Roar", "Fire"] {
        let sound = crate::model_sounds::Alternative {
            path: format!("Sounds/{event}.wav"),
            weight: 1,
            volume: 1.0,
            pitch: 1.0,
            variation: 0.0,
            looped: false,
            front_blend: false,
        };
        anims.book.teach(audio, "roarer.mdl", event, &[sound]);
    }
    anims
}

/// Puppet `id` stands at `x` and plays `clip`, `phase` seconds in.
fn plays(anims: &mut AnimAudio, audio: &mut NullAudio, id: u32, clip: &str, phase: f32, x: f32) {
    let now = Playing {
        id: EntityId::new(id, 0),
        ep_path: "roarer.ep",
        clip,
        phase,
        looped: true,
        pass: 0,
        position: Vec3::new(x, 0.0, 0.0),
        evil: true,
        alive: true,
        wading: None,
    };
    anims.hear(
        audio,
        &ss2_vfs::MemoryVfs::new(),
        Vec3::ZERO,
        &|_| None,
        &|_, _| None,
        std::iter::once(now),
    );
}

/// The voices of `audio` in the order they started, and whether each still sounds.
fn started(audio: &NullAudio) -> Vec<(VoiceId, bool)> {
    let play = |call: &AudioCall| match *call {
        AudioCall::Play { voice, .. } => Some((voice, audio.is_playing(voice))),
        _ => None,
    };
    audio.calls().iter().filter_map(play).collect()
}

/// T06-090: the sounds of a puppet's animations take its four sources in turn: the fifth cuts the first.
#[test]
fn the_fifth_sound_of_a_puppet_cuts_its_first() {
    let mut audio = NullAudio::new();
    let mut anims = roarer(&mut audio);
    for _ in 0..5 {
        plays(&mut anims, &mut audio, 1, "Fire", 0.0, 0.0);
        plays(&mut anims, &mut audio, 1, "Fire", 0.2, 0.0);
    }
    let sounds: Vec<bool> = started(&audio).iter().map(|v| v.1).collect();
    assert_eq!(sounds, [false, true, true, true, true]);
    // Another puppet has sources of its own.
    plays(&mut anims, &mut audio, 2, "Fire", 0.0, 0.0);
    plays(&mut anims, &mut audio, 2, "Fire", 0.2, 0.0);
    assert_eq!(audio.playing_count(), 5);
}

/// T06-090: a sound that an animation started goes with its puppet: the shots of a craft do not fall behind it.
#[test]
fn a_sound_of_an_animation_goes_with_its_puppet() {
    let mut audio = NullAudio::new();
    let mut anims = roarer(&mut audio);
    plays(&mut anims, &mut audio, 1, "Fire", 0.0, 0.0);
    plays(&mut anims, &mut audio, 1, "Fire", 0.2, 3.0);
    plays(&mut anims, &mut audio, 1, "Fire", 0.3, 9.0);
    let (voice, _) = started(&audio)[0];
    let place = audio.voice(voice).unwrap().1.spatial.unwrap().position;
    assert_eq!(place, Vec3::new(9.0, 0.0, 0.0));
}

/// T06-090: a roar in an animation comes from the source of the puppet's cries: a cry cuts it, and it cuts a cry.
#[test]
fn a_roar_and_a_cry_of_one_puppet_cut_each_other() {
    let mut audio = NullAudio::new();
    let mut anims = roarer(&mut audio);
    let mut cries = crate::enemy_sound::EnemyAudio::new();
    let roar = |anims: &mut AnimAudio,
                cries: &mut crate::enemy_sound::EnemyAudio,
                audio: &mut NullAudio| {
        plays(anims, audio, 1, "Roar", 0.0, 0.0);
        plays(anims, audio, 1, "Roar", 0.2, 0.0);
        for (puppet, voice) in anims.take_spoken() {
            cries.spoke(audio, puppet, voice);
        }
    };
    roar(&mut anims, &mut cries, &mut audio);
    let line = ss2_game::world_sounds::WorldSound::Voice {
        entity: EntityId::new(1, 0),
        sound: "Sounds/Cry.wav".into(),
        position: Vec3::ZERO,
        volume: 1.0,
        pitch: 1.0,
        variation: 0.0,
    };
    let gameplay = GameplayWorld::default();
    cries.lines(&mut audio, &ss2_vfs::MemoryVfs::new(), &gameplay, &[line]);
    roar(&mut anims, &mut cries, &mut audio);
    let sounds: Vec<bool> = started(&audio).iter().map(|v| v.1).collect();
    assert_eq!(sounds, [false, false, true], "roar, cry, roar");
}
